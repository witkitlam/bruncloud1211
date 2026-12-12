//! 独立数据库下验证预先占用的本机端口可交给服务，避免误连其他程序。

#[tokio::test]
async fn server_accepts_owned_local_listener() -> Result<(), Box<dyn std::error::Error>> {
    let directory = tempfile::tempdir()?;
    let database_path = directory.path().join("test.sqlite");
    std::env::set_var(
        "BURNCLOUD_DATABASE_URL",
        burncloud_database::sqlite_url(&database_path.to_string_lossy(), cfg!(windows), true),
    );
    std::env::set_var("JWT_SECRET", "test-only-jwt-secret");
    std::env::set_var("BURNCLOUD_INTERNAL_SECRET", "test-only-internal-secret");
    std::env::set_var(
        "MASTER_KEY",
        "0000000000000000000000000000000000000000000000000000000000000000",
    );
    std::env::set_var("SKIP_INITIAL_PRICE_SYNC", "1");
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let address = listener.local_addr()?;
    let task = tokio::spawn(burncloud_server::start_server_on_listener(listener, false));
    let client = reqwest::Client::builder().no_proxy().build()?;
    let mut healthy = false;
    for _ in 0..100 {
        if let Ok(response) = client.get(format!("http://{address}/health")).send().await {
            if response.status().is_success() {
                healthy = true;
                break;
            }
        }
        if task.is_finished() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    assert!(healthy, "绑定的本机服务未通过健康检查");
    task.abort();
    drop(task.await); // The task was explicitly aborted as test cleanup.
    Ok(())
}

#[tokio::test]
async fn terminal_management_routes_require_private_header(
) -> Result<(), Box<dyn std::error::Error>> {
    let directory = tempfile::tempdir()?;
    let database_path = directory.path().join("test.sqlite");
    std::env::set_var(
        "BURNCLOUD_DATABASE_URL",
        burncloud_database::sqlite_url(&database_path.to_string_lossy(), cfg!(windows), true),
    );
    std::env::set_var("JWT_SECRET", "test-only-jwt-secret");
    std::env::set_var("BURNCLOUD_INTERNAL_SECRET", "test-only-internal-secret");
    std::env::set_var(
        "MASTER_KEY",
        "0000000000000000000000000000000000000000000000000000000000000000",
    );
    std::env::set_var("SKIP_INITIAL_PRICE_SYNC", "1");
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let address = listener.local_addr()?;
    let task = tokio::spawn(burncloud_server::start_terminal_server_on_listener(
        listener,
    ));
    let client = reqwest::Client::builder().no_proxy().build()?;
    let url = format!("http://{address}/api/node/hardware");
    for _ in 0..100 {
        if client
            .get(format!("http://{address}/health"))
            .send()
            .await
            .is_ok_and(|r| r.status().is_success())
        {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    assert_eq!(
        client.get(&url).send().await?.status(),
        reqwest::StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        client
            .get(&url)
            .header("X-Internal-Secret", "test-only-internal-secret")
            .send()
            .await?
            .status(),
        reqwest::StatusCode::OK
    );
    task.abort();
    drop(task.await); // The task was explicitly aborted as test cleanup.
    Ok(())
}
