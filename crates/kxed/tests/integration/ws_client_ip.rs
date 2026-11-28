//! WebSocket 的按来源配额与 `ws.client_ip()` 跟随 SecurityPlugin 还原的 `ClientIp`：
//! 经同一个可信代理进来的客户端各占自己的名额，左侧伪造的转发项换不到新名额。

use futures_util::StreamExt;
use kxed::app::Running;
use kxed::net::Ws;
use kxed::plugins::security::SecurityPlugin;
use kxed::prelude::*;
use kxed::serde_json::json;
use kxed_core::testing::EVENT_LIMIT;
use tokio_tungstenite::tungstenite::{client::IntoClientRequest, Message};

type Socket =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

async fn echo_client_ip(mut socket: Ws) -> Result<(), AppErr> {
    let client = socket
        .client_ip()
        .map(|ip| ip.to_string())
        .unwrap_or_default();
    socket.send_text(client)?;
    while socket.recv().await?.is_some() {}
    Ok(())
}

async fn start() -> Running {
    App::new()
        .config(crate::transport_limits::transport_config(&[
            ("security.trusted_proxy.policy", json!("forwarded_headers")),
            ("security.trusted_proxy.cidrs", json!(["127.0.0.0/8"])),
            ("server.connections.max_per_source", json!(1)),
            ("server.connections.exempt_sources", json!([])),
        ]))
        .plugin(SecurityPlugin::new())
        .ws("/client", echo_client_ip)
        .start()
        .await
        .expect("start")
}

/// Security 要求 WebSocket 握手带同源 Origin；代理写入的 `X-Forwarded-For` 决定客户端地址。
async fn connect(
    running: &Running,
    forwarded_for: &str,
) -> Result<Socket, tokio_tungstenite::tungstenite::Error> {
    let addr = running.http_addr();
    let mut request = format!("ws://{addr}/client").into_client_request().unwrap();
    let headers = request.headers_mut();
    headers.insert("origin", format!("http://{addr}").parse().unwrap());
    headers.insert("x-forwarded-for", forwarded_for.parse().unwrap());
    tokio_tungstenite::connect_async(request)
        .await
        .map(|(socket, _)| socket)
}

async fn first_text(socket: &mut Socket) -> String {
    loop {
        let message = tokio::time::timeout(EVENT_LIMIT, socket.next())
            .await
            .expect("a frame in time")
            .expect("the connection stays open")
            .expect("WebSocket read");
        match message {
            Message::Text(text) => return text.as_str().to_owned(),
            Message::Ping(_) | Message::Pong(_) => {}
            other => panic!("expected a text frame, got {other:?}"),
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_source_quota_and_client_ip_follow_the_client_restored_by_security() {
    let running = start().await;
    let mut first = connect(&running, "203.0.113.7")
        .await
        .expect("first client");
    assert_eq!(first_text(&mut first).await, "203.0.113.7");
    let mut second = connect(&running, "198.51.100.4, 127.0.0.1")
        .await
        .expect("another client behind the same proxy has its own quota");
    assert_eq!(first_text(&mut second).await, "198.51.100.4");
    let rejected = connect(&running, "6.6.6.6, 203.0.113.7")
        .await
        .expect_err("the first client is over its quota");
    assert!(
        matches!(
            &rejected,
            tokio_tungstenite::tungstenite::Error::Http(response)
                if response.status() == kxed::axum::http::StatusCode::TOO_MANY_REQUESTS
        ),
        "{rejected:?}"
    );
    drop((first, second));
    running.shutdown().await.expect("shutdown");
}
