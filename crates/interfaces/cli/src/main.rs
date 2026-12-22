#[cfg(all(feature = "desktop", any(windows, target_os = "macos")))]
use anyhow::Context;
use anyhow::Result;
use std::env;
use std::io::Write;
use std::path::{Path, PathBuf};

mod cli;

fn main() -> Result<()> {
    let args: Vec<String> = env::args().collect();
    if matches!(
        args.get(1).map(String::as_str),
        Some("terminal" | "__terminal_service")
    ) {
        return run_async_cli(&args[1..]);
    }
    // Repository setup must not generate runtime secrets or initialize logging.
    if args.get(1).map(String::as_str) == Some("code") {
        return run_async_cli(&args[1..]);
    }

    // 静态帮助不应触发运行时配置、密钥或日志初始化。
    if matches!(
        args.get(1).map(String::as_str),
        Some("--help" | "-h" | "--version" | "-V")
    ) {
        return run_async_cli(&args[1..]);
    }

    // Load only BurnCloud's private user-data configuration, never a project/current-directory dotenv.
    load_runtime_env()?;

    // Generate and persist required secrets on first local startup.
    ensure_runtime_secrets()?;
    configure_default_log_directory()?;

    #[cfg(all(feature = "desktop", any(windows, target_os = "macos")))]
    if args.len() == 1 || args.get(1).is_some_and(|command| command == "client") {
        configure_gui_data_directories(&burncloud_data_directory()?)?;
    }

    // For CLI commands (not server/router), suppress INFO logs on stdout
    let is_server = args.len() >= 2 && matches!(args[1].as_str(), "server" | "router" | "client");
    if !is_server {
        env::set_var("RUST_LOG", "error");
    }

    // 初始化日志（tracing-subscriber + 文件输出）
    let _logging_guards = burncloud_server::logging::init_logging();

    match args.as_slice() {
        [_] => {
            // Native desktop application (no args).
            #[cfg(all(feature = "desktop", any(windows, target_os = "macos")))]
            {
                run_desktop_client()?;
            }

            #[cfg(not(all(feature = "desktop", any(windows, target_os = "macos"))))]
            {
                println!("Starting BurnCloud Server with LiveView (Headless Mode)...");
                run_async_server()?;
            }
        }
        [_, subcommand, _rest @ ..] => {
            match subcommand.as_str() {
                "client" => {
                    #[cfg(all(feature = "desktop", any(windows, target_os = "macos")))]
                    run_desktop_client()?;

                    #[cfg(not(all(feature = "desktop", any(windows, target_os = "macos"))))]
                    {
                        println!("Desktop GUI is only available on Windows and macOS.");
                        println!("On Linux, use 'burncloud server' to start the web dashboard.");
                    }
                }
                "server" | "router" => {
                    run_async_server()?;
                }
                _ => {
                    // 处理其他命令
                    run_async_cli(&args[1..])?;
                }
            }
        }
        [] => {
            // 空参数数组 (理论上不应该发生)
            crate::cli::configure_local_runtime_auth()
                .context("Failed to configure local model authentication")?;
            crate::cli::commands::show_help();
        }
    }

    Ok(())
}

/// Check whether the current MASTER_KEY is valid (present, valid hex, exactly 32 bytes).
fn is_valid_master_key() -> bool {
    let val = match env::var("MASTER_KEY") {
        Ok(v) => v,
        Err(_) => return false,
    };
    is_valid_master_key_value(&val)
}

fn is_valid_master_key_value(value: &str) -> bool {
    hex::decode(value.trim())
        .ok()
        .map(|bytes| bytes.len() == 32)
        .unwrap_or(false)
}

const RUNTIME_SECRET_NAMES: [&str; 3] = ["MASTER_KEY", "JWT_SECRET", "BURNCLOUD_INTERNAL_SECRET"];

fn burncloud_data_directory() -> Result<PathBuf> {
    let directory = dirs::data_local_dir()
        .ok_or_else(|| anyhow::anyhow!("无法解析 BurnCloud 用户数据目录"))?
        .join("BurnCloud");
    std::fs::create_dir_all(&directory)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&directory, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(directory)
}

fn configure_gui_data_directories(root: &Path) -> Result<()> {
    std::fs::create_dir_all(root)?;
    for directory in [
        root.join("logs"),
        root.join("models"),
        root.join("runtimes"),
    ] {
        std::fs::create_dir_all(&directory)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&directory, std::fs::Permissions::from_mode(0o700))?;
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(root, std::fs::Permissions::from_mode(0o700))?;
    }

    // Desktop GUI storage is fixed to the official user-data root. Test-only overrides must
    // never leak into a normal launch and BURNCLOUD_FRESH_DB must not erase user data.
    env::remove_var("BURNCLOUD_DATABASE_URL");
    env::remove_var("BURNCLOUD_FRESH_DB");
    env::set_var("LOG_DIR", root.join("logs"));
    env::set_var("BURNCLOUD_MODEL_DATA_DIR", root.join("models"));
    env::set_var("BURNCLOUD_RUNTIME_CACHE_DIR", root.join("runtimes"));
    Ok(())
}

fn configure_default_log_directory() -> Result<()> {
    if env::var_os("LOG_DIR").is_some() {
        return Ok(());
    }
    let log_dir = burncloud_data_directory()?.join("logs");
    std::fs::create_dir_all(&log_dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&log_dir, std::fs::Permissions::from_mode(0o700))?;
    }
    env::set_var("LOG_DIR", log_dir);
    Ok(())
}

/// BurnCloud 私有运行配置固定保存在用户数据目录，不随工作目录变化。
fn env_file_path() -> Result<PathBuf> {
    Ok(burncloud_data_directory()?.join(".env"))
}

fn migrate_legacy_runtime_env(legacy_path: &Path, destination: &Path) -> Result<()> {
    if destination.exists() {
        return Ok(());
    }
    if !legacy_path.is_file() {
        return Ok(());
    }
    let mut values = Vec::new();
    for entry in dotenvy::from_path_iter(legacy_path)? {
        let (key, value) = entry?;
        if RUNTIME_SECRET_NAMES.contains(&key.as_str()) && !value.trim().is_empty() {
            values.push((key, value));
        }
    }
    if values.is_empty() {
        return Ok(());
    }
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(destination)?;
    for (key, value) in values {
        writeln!(file, "{key}={value}")?;
    }
    file.sync_all()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(destination, std::fs::Permissions::from_mode(0o600))?;
        std::fs::set_permissions(legacy_path, std::fs::Permissions::from_mode(0o600))?;
    }
    Ok(())
}

fn load_runtime_env() -> Result<()> {
    let path = env_file_path()?;
    if let Some(legacy_path) = dirs::home_dir().map(|home| home.join(".env")) {
        migrate_legacy_runtime_env(&legacy_path, &path)?;
    }
    if path.is_file() {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
        }
        dotenvy::from_path(path)?;
    }
    Ok(())
}

fn persisted_env_value(name: &str) -> Result<Option<String>> {
    let path = env_file_path()?;
    if !path.is_file() {
        return Ok(None);
    }
    for entry in dotenvy::from_path_iter(path)? {
        let (key, value) = entry?;
        if key == name && !value.trim().is_empty() {
            return Ok(Some(value));
        }
    }
    Ok(None)
}

/// Replace or append a value in the private BurnCloud config before exposing it to this process.
fn persist_env_value(name: &str, value: &str) -> Result<()> {
    let env_path = env_file_path()?;
    let line = format!("{name}={value}");
    let prefix = format!("{name}=");
    let content = if env_path.exists() {
        let existing = std::fs::read_to_string(&env_path)?;
        let mut found = false;
        let lines: String = existing
            .lines()
            .map(|existing_line| {
                if existing_line.starts_with(&prefix) {
                    found = true;
                    line.clone()
                } else {
                    existing_line.to_string()
                }
            })
            .collect::<Vec<_>>()
            .join("\n");
        if found {
            lines + "\n"
        } else {
            lines + "\n" + &line + "\n"
        }
    } else {
        line + "\n"
    };

    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&env_path)?;
    file.write_all(content.as_bytes())?;
    file.sync_all()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&env_path, std::fs::Permissions::from_mode(0o600))?;
    }

    env::set_var(name, value);
    Ok(())
}

fn random_secret() -> String {
    let key: [u8; 32] = rand::random();
    hex::encode(key)
}

/// Ensure all required runtime secrets exist and remain stable across restarts.
fn ensure_runtime_secrets() -> Result<()> {
    if !is_valid_master_key() {
        if let Some(value) =
            persisted_env_value("MASTER_KEY")?.filter(|value| is_valid_master_key_value(value))
        {
            env::set_var("MASTER_KEY", value);
        } else {
            persist_env_value("MASTER_KEY", &random_secret())?;
        }
    }

    for name in ["JWT_SECRET", "BURNCLOUD_INTERNAL_SECRET"] {
        let is_present = env::var(name)
            .map(|value| !value.trim().is_empty())
            .unwrap_or(false);
        if !is_present {
            if let Some(value) = persisted_env_value(name)? {
                env::set_var(name, value);
            } else {
                persist_env_value(name, &random_secret())?;
            }
        }
    }
    Ok(())
}

#[cfg(all(feature = "desktop", any(windows, target_os = "macos")))]
fn run_desktop_client() -> Result<()> {
    crate::cli::configure_local_runtime_auth()
        .context("Failed to configure local model authentication")?;
    let rt = tokio::runtime::Runtime::new()
        .context("Failed to initialize the background server runtime")?;
    let host = std::env::var("HOST").unwrap_or_else(|_| "127.0.0.1".to_string());
    let port = std::env::var("PORT")
        .unwrap_or_else(|_| burncloud_common::constants::DEFAULT_PORT.to_string())
        .parse()
        .unwrap_or(burncloud_common::constants::DEFAULT_PORT);
    let listener = rt
        .block_on(burncloud_server::bind_desktop_server(&host, port))
        .with_context(|| format!("本机服务无法监听 {host}:{port}，请检查该端口是否已被占用"))?;
    let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel();
    let server_thread = std::thread::spawn(move || {
        rt.block_on(burncloud_server::start_desktop_server_on_listener(
            listener,
            shutdown_rx,
        ))
    });
    burncloud_client::launch_gui_with_tray_on_exit(move || {
        finish_desktop_server(shutdown_tx, server_thread)
    });
    Ok(())
}

#[cfg(all(feature = "desktop", any(windows, target_os = "macos")))]
#[expect(
    clippy::cognitive_complexity,
    reason = "桌面退出必须分别记录关闭信号、服务返回和线程异常"
)]
fn finish_desktop_server(
    shutdown_tx: tokio::sync::oneshot::Sender<()>,
    server_thread: std::thread::JoinHandle<Result<()>>,
) {
    if shutdown_tx.send(()).is_err() {
        tracing::warn!("客户端退出时，本机服务已提前结束");
    }
    match server_thread.join() {
        Ok(Ok(())) => tracing::info!("本机服务及所属模型进程已关闭"),
        Ok(Err(error)) => tracing::error!(%error, "本机服务关闭失败"),
        Err(_) => tracing::error!("本机服务线程异常退出"),
    }
}

#[tokio::main]
async fn run_async_server() -> Result<()> {
    crate::cli::configure_local_runtime_auth()
        .context("Failed to configure local model authentication")?;
    let host = std::env::var("HOST").unwrap_or_else(|_| "127.0.0.1".to_string());
    let port = std::env::var("PORT")
        .unwrap_or_else(|_| burncloud_common::constants::DEFAULT_PORT.to_string())
        .parse()
        .unwrap_or(burncloud_common::constants::DEFAULT_PORT);
    burncloud_server::start_server(&host, port, true).await
}

#[tokio::main]
async fn run_async_cli(args: &[String]) -> Result<()> {
    crate::cli::commands::handle_command(args).await
}

#[cfg(test)]
#[path = "main_tests.rs"]
mod tests;
