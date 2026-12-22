use super::bind_desktop_server;
use tokio::net::TcpListener;

#[tokio::test]
async fn desktop_server_reports_an_occupied_port_before_startup() {
    let occupied = TcpListener::bind("127.0.0.1:0").await.expect("临时端口");
    let port = occupied.local_addr().expect("监听地址").port();

    assert!(bind_desktop_server("127.0.0.1", port).await.is_err());
}

#[tokio::test]
async fn desktop_server_reserves_the_port_for_its_own_runtime() {
    let listener = bind_desktop_server("127.0.0.1", 0)
        .await
        .expect("预先绑定本机端口");
    let address = listener.local_addr().expect("已绑定地址");

    assert!(TcpListener::bind(address).await.is_err());
}
