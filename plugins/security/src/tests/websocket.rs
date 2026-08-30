use super::support::{repository, secured};
use axum::extract::ws::WebSocketUpgrade;
use axum::http::header::{ACCESS_CONTROL_ALLOW_ORIGIN, ORIGIN};
use axum::http::{HeaderValue, StatusCode};
use axum::routing::get;
use axum::Router;
use serde_json::json;
use tokio::net::TcpListener;
use tokio_tungstenite::connect_async;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::Error;

async fn upgrade(websocket: WebSocketUpgrade) -> axum::response::Response {
    websocket.on_upgrade(|socket| async move {
        drop(socket);
    })
}

#[tokio::test]
async fn separate_websocket_graph_receives_security_and_rate_layers() {
    let repository = repository(&[
        (
            "security.cors.allow_origins",
            json!(["https://client.example"]),
        ),
        ("security.rate_limit.requests_per_second", json!(1)),
        ("security.rate_limit.burst", json!(1)),
    ]);
    let mut app = secured(
        repository,
        Router::new(),
        Some(Router::new().route("/ws", get(upgrade))),
    )
    .await;
    let websocket = app.websocket.take().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        axum::serve(listener, websocket).await.unwrap();
    });

    let request = handshake(address);
    let (socket, first) = connect_async(request).await.unwrap();
    assert_eq!(first.status(), StatusCode::SWITCHING_PROTOCOLS);
    assert_eq!(
        first.headers()[ACCESS_CONTROL_ALLOW_ORIGIN],
        "https://client.example"
    );
    assert!(first.headers().contains_key("strict-transport-security"));
    drop(socket);

    let error = connect_async(handshake(address)).await.unwrap_err();
    let Error::Http(second) = error else {
        panic!("expected an HTTP rate-limit response");
    };
    assert_eq!(second.status(), StatusCode::TOO_MANY_REQUESTS);
    server.abort();
    app.manager.shutdown().await.unwrap();
}

fn handshake(address: std::net::SocketAddr) -> axum::http::Request<()> {
    let mut request = format!("ws://{address}/ws").into_client_request().unwrap();
    request
        .headers_mut()
        .insert(ORIGIN, HeaderValue::from_static("https://client.example"));
    request
}
