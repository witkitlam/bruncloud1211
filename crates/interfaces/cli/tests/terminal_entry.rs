//! 从真实命令入口检查静态帮助，不允许初始化用户环境。

use std::process::Command;

#[test]
fn help_is_read_only() {
    let directory = tempfile::tempdir().unwrap_or_else(|error| panic!("测试目录: {error}"));
    let output = Command::new(env!("CARGO_BIN_EXE_burncloud"))
        .arg("--help")
        .current_dir(directory.path())
        .env_remove("MASTER_KEY")
        .env_remove("JWT_SECRET")
        .env_remove("BURNCLOUD_INTERNAL_SECRET")
        .output()
        .unwrap_or_else(|error| panic!("帮助命令未启动: {error}"));
    assert!(output.status.success(), "帮助命令应成功");
    assert!(
        !directory.path().join(".env").exists(),
        "帮助不能生成密钥文件"
    );
    assert!(
        !directory.path().join("logs").exists(),
        "帮助不能初始化日志"
    );
    assert!(!output.stdout.is_empty(), "帮助应显示可用命令");
}

#[test]
fn terminal_help_explains_the_interactive_entry_without_creating_runtime_data() {
    let directory = tempfile::tempdir().unwrap_or_else(|error| panic!("测试目录: {error}"));
    let output = Command::new(env!("CARGO_BIN_EXE_burncloud"))
        .args(["terminal", "--help"])
        .current_dir(directory.path())
        .output()
        .unwrap_or_else(|error| panic!("终端帮助未启动: {error}"));
    assert!(output.status.success());
    assert!(String::from_utf8_lossy(&output.stdout).contains("终端"));
    assert!(String::from_utf8_lossy(&output.stdout).contains("--gui"));
    assert!(!directory.path().join(".env").exists());
    assert!(!directory.path().join("logs").exists());
}

#[test]
fn terminal_menu_can_exit_without_downloading_a_model() {
    use std::io::Write;
    use std::process::Stdio;
    let directory = tempfile::tempdir().unwrap_or_else(|error| panic!("测试目录: {error}"));
    let mut child = Command::new(env!("CARGO_BIN_EXE_burncloud"))
        .args(["terminal", "--data-dir"])
        .arg(directory.path().join("数据 目录"))
        .current_dir(directory.path())
        .env_remove("BURNCLOUD_DATABASE_URL")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap_or_else(|error| panic!("终端未启动: {error}"));
    child.stdin.take().unwrap().write_all(b"q\n").unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success(), "终端菜单退出失败");
    assert!(String::from_utf8_lossy(&output.stdout).contains("选择模型"));
    assert!(!directory.path().join(".env").exists());
    assert!(directory
        .path()
        .join("数据 目录")
        .join("terminal.sqlite")
        .exists());
    let database_path = directory.path().join("数据 目录").join("terminal.sqlite");
    let runtime_key_path = directory.path().join("数据 目录").join("runtime-api-key");
    let runtime_key = std::fs::read_to_string(&runtime_key_path).unwrap();
    assert_eq!(runtime_key.trim().len(), 64, "终端应生成独立的模型访问凭证");
    assert!(runtime_key
        .trim()
        .bytes()
        .all(|byte| byte.is_ascii_hexdigit()));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(runtime_key_path)
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
    }
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let active_demo_keys: i64 = runtime.block_on(async {
        let url =
            burncloud_database::sqlite_url(&database_path.to_string_lossy(), cfg!(windows), false);
        let db = burncloud_database::create_database_with_url(&url)
            .await
            .unwrap();
        burncloud_database::sqlx::query_scalar(
            "SELECT count(*) FROM user_api_keys WHERE user_id = ? AND name = ? AND status = 1",
        )
        .bind("demo-user")
        .bind("Demo Token")
        .fetch_one(db.get_connection().unwrap().pool())
        .await
        .unwrap()
    });
    assert_eq!(active_demo_keys, 0, "终端不应启用公开演示凭据");
    stop_test_service(&directory.path().join("数据 目录"));
}

#[test]
fn terminal_can_search_existing_catalog_without_downloading() {
    use std::io::Write;
    use std::process::Stdio;
    let directory = tempfile::tempdir().unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_burncloud"))
        .args(["terminal", "--data-dir"])
        .arg(directory.path().join("终端目录"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"2\nqwen3-4b\n0\nq\nq\n")
        .unwrap();
    let output = child.wait_with_output().unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "搜索菜单应正常退出: {stdout}");
    assert!(
        stdout.contains("Qwen/Qwen3-4B-GGUF"),
        "应显示项目目录中的匹配模型: {stdout}"
    );
    assert!(
        !stdout.contains("正在检查和准备模型"),
        "搜索目录不能启动下载"
    );
    stop_test_service(&directory.path().join("终端目录"));
}

fn stop_test_service(path: &std::path::Path) {
    let output = Command::new(env!("CARGO_BIN_EXE_burncloud"))
        .args(["terminal", "--stop", "--data-dir"])
        .arg(path)
        .output()
        .unwrap_or_else(|error| panic!("启动停止命令失败：{error}"));
    assert!(output.status.success(), "测试后台应能停止");
}

#[test]
fn repeated_terminal_entry_reuses_backend_and_can_stop_it() {
    use std::{io::Write, process::Stdio};
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("profile");
    let run = || {
        let mut child = Command::new(env!("CARGO_BIN_EXE_burncloud"))
            .args(["terminal", "--data-dir"])
            .arg(&path)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(b"q\n").unwrap();
        assert!(child.wait_with_output().unwrap().status.success());
    };
    run();
    let first = std::fs::read_to_string(path.join("service.json")).unwrap();
    run();
    let second = std::fs::read_to_string(path.join("service.json")).unwrap();
    assert_eq!(first, second, "重复进入应连接同一后台");
    stop_test_service(&path);
}

#[test]
fn concurrent_terminal_entries_share_one_profile_without_startup_conflicts() {
    use std::{io::Write, process::Stdio};
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("profile");
    let launch = || {
        let mut child = Command::new(env!("CARGO_BIN_EXE_burncloud"))
            .args(["terminal", "--data-dir"])
            .arg(&path)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(b"q\n").unwrap();
        child
    };
    let first = launch();
    let second = launch();
    assert!(first.wait_with_output().unwrap().status.success());
    assert!(second.wait_with_output().unwrap().status.success());
    stop_test_service(&path);
}
