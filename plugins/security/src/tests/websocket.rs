use super::support::{repository, secured};
use axum::body::Body;
use axum::extract::ws::WebSocketUpgrade;
use axum::http::header::{ACCESS_CONTROL_ALLOW_ORIGIN, ORIGIN};
use axum::http::{HeaderValue, Request, StatusCode};
use axum::routing::get;
use axum::Router;
use serde_json::json;
use tokio::net::TcpListener;
use tokio_tungstenite::connect_async;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::Error;
use tower::ServiceExt;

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
    handshake_from(address, "https://client.example")
}

fn handshake_from(address: std::net::SocketAddr, origin: &str) -> axum::http::Request<()> {
    let mut request = format!("ws://{address}/ws").into_client_request().unwrap();
    request
        .headers_mut()
        .insert(ORIGIN, HeaderValue::from_str(origin).unwrap());
    request
}

#[tokio::test]
async fn enforced_origin_rejects_cross_origin_websocket_upgrades() {
    let repository = repository(&[
        (
            "security.cors.allow_origins",
            json!(["https://client.example"]),
        ),
        ("security.cors.enforce_websocket_origin", json!(true)),
    ]);
    let mut app = secured(
        repository,
        Router::new().route("/plain", get(|| async { "ok" })),
        Some(Router::new().route("/ws", get(upgrade))),
    )
    .await;
    let websocket = app.websocket.take().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        axum::serve(listener, websocket).await.unwrap();
    });

    let error = connect_async(handshake_from(address, "https://evil.example"))
        .await
        .unwrap_err();
    let Error::Http(rejected) = error else {
        panic!("expected an HTTP forbidden response");
    };
    assert_eq!(rejected.status(), StatusCode::FORBIDDEN);

    let (socket, accepted) = connect_async(handshake_from(address, "https://client.example"))
        .await
        .unwrap();
    assert_eq!(accepted.status(), StatusCode::SWITCHING_PROTOCOLS);
    drop(socket);

    let plain = Request::builder()
        .uri("/plain")
        .header(ORIGIN, "https://evil.example")
        .body(Body::empty())
        .unwrap();
    let response = app.http.oneshot(plain).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    server.abort();
    app.manager.shutdown().await.unwrap();
}

#[tokio::test]
async fn enforced_origin_requires_an_explicit_allowlist() {
    let error = repository(&[("security.cors.enforce_websocket_origin", json!(true))])
        .section::<crate::SecurityConfig>()
        .err()
        .expect("enforcing without an allowlist must fail")
        .to_string();
    assert!(error.contains("enforce_websocket_origin"), "{error}");
}
