use super::EdlRpcClient;
use mockito::Matcher;
use serde_json::json;
use std::error::Error;
use std::fs;
use std::process::Stdio;
use std::time::Duration;
use tokio::process::Command;
use tokio::time::sleep;
use url::Url;

#[tokio::test]
async fn slow_initial_download_submission_waits_for_executor_response() -> Result<(), Box<dyn Error>>
{
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let address = listener.local_addr()?;
    let server = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await?;
        let mut request = [0_u8; 4096];
        let _size = stream.read(&mut request).await?;
        sleep(Duration::from_millis(2500)).await;
        let body = r#"{"jsonrpc":"2.0","id":1,"result":"task-1"}"#;
        let response = format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", body.len(), body);
        stream.write_all(response.as_bytes()).await
    });
    let endpoint = Url::parse(&format!("http://{address}/jsonrpc"))?;
    let client = EdlRpcClient::new(endpoint)?;
    let task = client
        .add_uri("https://example.invalid/model.gguf", "/models/model.gguf")
        .await?;
    assert_eq!(task, "task-1");
    server.await??;
    Ok(())
}

#[tokio::test]
async fn bundled_executor_starts_without_developer_paths() -> Result<(), Box<dyn Error>> {
    let config = super::EdlProcessConfig::new()?;
    #[cfg(not(windows))]
    assert!(config.executable.starts_with(
        config
            ._bundled
            .as_ref()
            .ok_or("内置下载器目录不存在")?
            .path()
    ));
    #[cfg(windows)]
    assert!(config.executable.starts_with(config._directory.path()));
    let mut command = Command::new(&config.executable);
    config.configure_command(&mut command);
    let output = command.arg("--help").output().await?;
    assert!(output.status.success());
    Ok(())
}

#[tokio::test]
async fn bundled_executor_starts_rpc_and_is_reaped() -> Result<(), Box<dyn Error>> {
    let runtime = super::ExecutorRuntime::start().await?;
    assert!(runtime.is_child_running().await?);
    assert!(runtime.rpc_client.get_global_stat().await.is_ok());
    runtime.shutdown().await?;
    assert!(!runtime.is_child_running().await?);
    Ok(())
}

#[test]
#[allow(
    clippy::panic_in_result_fn,
    reason = "测试断言用于验证 edl 配置路径与内容"
)]
fn edl_process_config_uses_user_agent_and_project_timeout_in_platform_config_locations(
) -> Result<(), Box<dyn Error>> {
    let source_dir = tempfile::tempdir()?;
    let source = source_dir
        .path()
        .join(if cfg!(windows) { "edl.exe" } else { "edl" });
    fs::write(&source, b"edl fixture")?;

    let config = super::EdlProcessConfig::for_executable(source.clone())?;
    let download_dir = dirs::data_local_dir()
        .ok_or("无法找到用户数据目录")?
        .join("BurnCloud")
        .join("models");
    let download_dir = serde_json::to_string(&download_dir.to_string_lossy())?;
    let expected_config = format!(
        "download_dir = {download_dir}\nuser_agent = \"{}\"\ntimeout_secs = {}\n",
        super::EDL_USER_AGENT,
        super::EDL_TIMEOUT_SECS
    );

    #[cfg(windows)]
    {
        assert_ne!(config.executable, source);
        assert_eq!(fs::read(&config.executable)?, b"edl fixture");
        assert_eq!(
            fs::read_to_string(config._directory.path().join("config.toml"))?,
            expected_config
        );
    }

    #[cfg(not(windows))]
    {
        assert_eq!(config.executable, source);
        assert_eq!(
            fs::read_to_string(config._directory.path().join(".config/edl/config.toml"))?,
            expected_config
        );
        assert_eq!(
            fs::read_to_string(
                config
                    ._directory
                    .path()
                    .join("Library/Application Support/edl/config.toml")
            )?,
            expected_config
        );
    }

    Ok(())
}

#[tokio::test]
async fn checks_edl_readiness_and_closes_rpc_client_idempotently() {
    let mut server = mockito::Server::new_async().await;
    let mock = server
        .mock("POST", "/jsonrpc")
        .match_body(Matcher::Json(json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "getGlobalStat",
            "params": [],
        })))
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(r#"{"jsonrpc":"2.0","id":1,"result":{"active":0}}"#)
        .expect(1)
        .create_async()
        .await;
    let Ok(endpoint) = Url::parse(&format!("{}/jsonrpc", server.url())) else {
        panic!("mock RPC URL should be valid");
    };
    let client = match EdlRpcClient::new(endpoint) {
        Ok(client) => client,
        Err(error) => panic!("mock RPC client should initialize: {error}"),
    };

    let result = client.get_global_stat().await;
    assert_eq!(
        result
            .as_ref()
            .ok()
            .and_then(|value| value["active"].as_u64()),
        Some(0)
    );
    assert!(client.close().is_ok());
    assert!(client.close().is_ok());
    assert!(client.get_global_stat().await.is_err());
    mock.assert_async().await;
}

#[tokio::test]
async fn submits_absolute_output_path_and_reads_stable_executor_id() {
    let mut server = mockito::Server::new_async().await;
    let mock = server
        .mock("POST", "/jsonrpc")
        .match_body(Matcher::Json(json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "addUri",
            "params": {
                "url": "https://example.invalid/model.gguf?token=hidden",
                "out": "/models/model.gguf",
            },
        })))
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(r#"{"jsonrpc":"2.0","id":1,"result":"edl-task-1"}"#)
        .expect(1)
        .create_async()
        .await;
    let Ok(endpoint) = Url::parse(&format!("{}/jsonrpc", server.url())) else {
        panic!("mock RPC URL should be valid");
    };
    let client = match EdlRpcClient::new(endpoint) {
        Ok(client) => client,
        Err(error) => panic!("mock RPC client should initialize: {error}"),
    };

    let task_id = match client
        .add_uri(
            "https://example.invalid/model.gguf?token=hidden",
            "/models/model.gguf",
        )
        .await
    {
        Ok(task_id) => task_id,
        Err(error) => panic!("edl addUri should return a task ID: {error}"),
    };
    assert_eq!(task_id, "edl-task-1");
    mock.assert_async().await;
}

#[tokio::test]
async fn reaps_edl_child_and_allows_repeated_shutdown() {
    if std::env::var_os("BURNCLOUD_EXECUTOR_TEST_CHILD").is_some() {
        std::future::pending::<()>().await;
        return;
    }

    let executable = match std::env::current_exe() {
        Ok(executable) => executable,
        Err(error) => panic!("test executable path should be available: {error}"),
    };
    let mut child = match Command::new(executable)
        .arg("--exact")
        .arg("executor::executor_runtime_tests::reaps_edl_child_and_allows_repeated_shutdown")
        .env("BURNCLOUD_EXECUTOR_TEST_CHILD", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
    {
        Ok(child) => child,
        Err(error) => panic!("test child process should start: {error}"),
    };
    sleep(Duration::from_millis(100)).await;
    assert!(matches!(child.try_wait(), Ok(None)));

    let Ok(endpoint) = Url::parse("http://127.0.0.1:1/jsonrpc") else {
        panic!("static RPC URL should be valid");
    };
    let rpc_client = match EdlRpcClient::new(endpoint.clone()) {
        Ok(client) => client,
        Err(error) => panic!("RPC client should initialize: {error}"),
    };
    let runtime = super::ExecutorRuntime {
        child: tokio::sync::Mutex::new(Some(child)),
        rpc_client,
        endpoint,
        _edl_config: None,
    };

    assert!(runtime.shutdown().await.is_ok());
    assert!(runtime.shutdown().await.is_ok());
}
