use super::support::{TestApp, repository, secured};
use crate::security::{SecurityMetrics, SecurityRejectReason};
use http_body_util::BodyExt as _;
use kxed_core::http::header::{ACCESS_CONTROL_ALLOW_ORIGIN, ORIGIN};
use kxed_core::http::ws::WsUpgrade;
use kxed_core::http::{Body, HeaderValue, Request, Response, Router, StatusCode, get};
use serde_json::{Value, json};
use std::net::SocketAddr;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;
use tokio::task::JoinHandle;
use tokio_tungstenite::connect_async;
use tokio_tungstenite::tungstenite::Error;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::handshake::derive_accept_key;

const CLIENT: &str = "https://client.example";
const EVIL: &str = "https://evil.example";

async fn upgrade(websocket: WsUpgrade) -> Response {
    let accept = derive_accept_key(websocket.sec_websocket_key().as_bytes());
    websocket.accept_response(&accept)
}

fn spawn_ws_server(listener: TcpListener, router: Router) -> JoinHandle<()> {
    let service = router.into_service();
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let service = service.clone();
            tokio::spawn(async move {
                let (reader, mut writer) = stream.into_split();
                let mut reader = BufReader::new(reader);
                let mut req_line = String::new();
                if reader.read_line(&mut req_line).await.unwrap_or(0) == 0 {
                    return;
                }
                let mut parts = req_line.trim_end().splitn(3, ' ');
                let (Some(method), Some(uri)) = (parts.next(), parts.next()) else {
                    return;
                };
                let mut builder = Request::builder().method(method).uri(uri);
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).await.unwrap_or(0) == 0 {
                        return;
                    }
                    let trimmed = line.trim_end_matches(['\r', '\n']);
                    if trimmed.is_empty() {
                        break;
                    }
                    if let Some((name, value)) = trimmed.split_once(':') {
                        builder = builder.header(name.trim(), value.trim());
                    }
                }
                let req = builder.body(Body::empty()).unwrap();
                let resp = service.call(req).await;
                let status = resp.status();
                let headers = resp.headers().clone();
                let body = resp.into_body().collect().await.unwrap().to_bytes();
                let mut head = format!(
                    "HTTP/1.1 {} {}\r\n",
                    status.as_u16(),
                    status.canonical_reason().unwrap_or("")
                );
                if status != StatusCode::SWITCHING_PROTOCOLS {
                    head.push_str(&format!("content-length: {}\r\n", body.len()));
                }
                for (name, value) in &headers {
                    if let Ok(val) = value.to_str() {
                        head.push_str(&format!("{name}: {val}\r\n"));
                    }
                }
                head.push_str("\r\n");
                let _ = writer.write_all(head.as_bytes()).await;
                if !body.is_empty() {
                    let _ = writer.write_all(&body).await;
                }
                let _ = writer.flush().await;
            });
        }
    })
}

async fn serve(overrides: &[(&str, Value)]) -> (TestApp, SocketAddr, JoinHandle<()>) {
    let mut app = secured(
        repository(overrides),
        Router::new().route("/plain", get(|| async { "ok" })),
        Some(Router::new().route("/ws", get(upgrade))),
    )
    .await;
    let websocket = app.websocket.take().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = spawn_ws_server(listener, websocket);
    (app, address, server)
}

fn handshake(address: SocketAddr, origin: Option<&str>) -> Request<()> {
    let mut request = format!("ws://{address}/ws").into_client_request().unwrap();
    if let Some(origin) = origin {
        request
            .headers_mut()
            .insert(ORIGIN, HeaderValue::from_str(origin).unwrap());
    }
    request
}

async fn status(address: SocketAddr, origin: Option<&str>) -> StatusCode {
    match connect_async(handshake(address, origin)).await {
        Ok((socket, response)) => {
            drop(socket);
            response.status()
        }
        Err(Error::Http(response)) => response.status(),
        Err(error) => panic!("unexpected handshake failure: {error}"),
    }
}

fn origin_rejects(app: &TestApp) -> u64 {
    let metrics = app.manager.app_state().get::<SecurityMetrics>().unwrap();
    metrics.reject_total(SecurityRejectReason::WebsocketOrigin)
}

#[tokio::test]
async fn separate_websocket_graph_receives_security_and_rate_layers() {
    let (mut app, address, server) = serve(&[
        ("security.cors.allow_origins", json!([CLIENT])),
        ("security.rate_limit.requests_per_second", json!(1)),
        ("security.rate_limit.burst", json!(1)),
    ])
    .await;
    let (socket, first) = connect_async(handshake(address, Some(CLIENT)))
        .await
        .unwrap();
    assert_eq!(first.status(), StatusCode::SWITCHING_PROTOCOLS);
    assert_eq!(first.headers()[ACCESS_CONTROL_ALLOW_ORIGIN], CLIENT);
    assert!(first.headers().contains_key("x-content-type-options"));
    drop(socket);
    assert_eq!(
        status(address, Some(CLIENT)).await,
        StatusCode::TOO_MANY_REQUESTS
    );
    server.abort();
    app.manager.shutdown().await.unwrap();
}

#[tokio::test]
async fn the_default_accepts_same_origin_and_rejects_cross_or_missing_origins() {
    let (mut app, address, server) = serve(&[]).await;
    let same = format!("http://{address}");
    assert_eq!(
        status(address, Some(&same)).await,
        StatusCode::SWITCHING_PROTOCOLS
    );
    assert_eq!(status(address, None).await, StatusCode::FORBIDDEN);
    assert_eq!(origin_rejects(&app), 1);
    assert_eq!(status(address, Some(EVIL)).await, StatusCode::FORBIDDEN);
    assert_eq!(origin_rejects(&app), 2);

    let plain = Request::builder()
        .uri("/plain")
        .header(ORIGIN, EVIL)
        .body(Body::empty())
        .unwrap();
    let response = app.http.call_oneshot(plain).await;
    assert_eq!(response.status(), StatusCode::OK);
    server.abort();
    app.manager.shutdown().await.unwrap();
}

#[tokio::test]
async fn explicit_origins_are_allowed_but_a_wildcard_does_not_widen_the_check() {
    let (mut app, address, server) =
        serve(&[("security.cors.allow_origins", json!([CLIENT]))]).await;
    assert_eq!(
        status(address, Some(CLIENT)).await,
        StatusCode::SWITCHING_PROTOCOLS
    );
    assert_eq!(status(address, Some(EVIL)).await, StatusCode::FORBIDDEN);
    server.abort();
    app.manager.shutdown().await.unwrap();

    let (mut app, address, server) = serve(&[("security.cors.allow_origins", json!(["*"]))]).await;
    assert_eq!(status(address, Some(EVIL)).await, StatusCode::FORBIDDEN);
    let same = format!("http://{address}");
    assert_eq!(
        status(address, Some(&same)).await,
        StatusCode::SWITCHING_PROTOCOLS
    );
    server.abort();
    app.manager.shutdown().await.unwrap();
}

#[tokio::test]
async fn disabling_enforcement_skips_the_origin_check() {
    let (mut app, address, server) =
        serve(&[("security.cors.enforce_websocket_origin", json!(false))]).await;
    assert_eq!(status(address, None).await, StatusCode::SWITCHING_PROTOCOLS);
    assert_eq!(
        status(address, Some(EVIL)).await,
        StatusCode::SWITCHING_PROTOCOLS
    );
    assert_eq!(origin_rejects(&app), 0);
    server.abort();
    app.manager.shutdown().await.unwrap();
}

#[tokio::test]
async fn cross_site_fetch_metadata_or_http_downgrade_over_https_is_refused() {
    let (mut app, address, server) =
        serve(&[("security.trusted_proxy.policy", json!("forwarded_headers"))]).await;
    let same_http = format!("http://{address}");
    let mut cross_meta = handshake(address, Some(&same_http));
    cross_meta
        .headers_mut()
        .insert("x-forwarded-for", HeaderValue::from_static("203.0.113.1"));
    cross_meta
        .headers_mut()
        .insert("sec-fetch-site", HeaderValue::from_static("cross-site"));
    match connect_async(cross_meta).await {
        Err(Error::Http(response)) => assert_eq!(response.status(), StatusCode::FORBIDDEN),
        other => panic!("expected 403 for cross-site metadata, got {other:?}"),
    }

    let mut downgraded = handshake(address, Some(&same_http));
    downgraded
        .headers_mut()
        .insert("x-forwarded-for", HeaderValue::from_static("203.0.113.1"));
    downgraded
        .headers_mut()
        .insert("x-forwarded-proto", HeaderValue::from_static("https"));
    match connect_async(downgraded).await {
        Err(Error::Http(response)) => assert_eq!(response.status(), StatusCode::FORBIDDEN),
        other => panic!("expected 403 for http origin over https, got {other:?}"),
    }

    let same_https = format!("https://{address}");
    let mut matching_https = handshake(address, Some(&same_https));
    matching_https
        .headers_mut()
        .insert("x-forwarded-for", HeaderValue::from_static("203.0.113.1"));
    matching_https
        .headers_mut()
        .insert("x-forwarded-proto", HeaderValue::from_static("https"));
    let (socket, response) = connect_async(matching_https).await.unwrap();
    assert_eq!(response.status(), StatusCode::SWITCHING_PROTOCOLS);
    drop(socket);
    server.abort();
    app.manager.shutdown().await.unwrap();
}

#[tokio::test]
async fn websocket_origin_exempt_paths_allows_exact_path_only_and_blocks_bypasses() {
    let ws_router = Router::new()
        .route("/s2s/ws", get(upgrade))
        .route("/ws", get(upgrade))
        .fallback(upgrade);
    let mut app = secured(
        repository(&[(
            "security.cors.websocket_origin_exempt_paths",
            json!(["/s2s/ws"]),
        )]),
        Router::new().route("/plain", get(|| async { "ok" })),
        Some(ws_router),
    )
    .await;
    let websocket = app.websocket.take().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = spawn_ws_server(listener, websocket);

    // 精确豁免路径无 Origin 放行。
    let exempt_req = format!("ws://{address}/s2s/ws")
        .into_client_request()
        .unwrap();
    let (socket, response) = connect_async(exempt_req).await.unwrap();
    assert_eq!(response.status(), StatusCode::SWITCHING_PROTOCOLS);
    drop(socket);

    // 非豁免路径与全部路径穿越、百分号编码、尾斜杠、前缀混淆均须 403 拒绝。
    let blocked_paths = [
        "/ws",
        "/s2s/ws/",
        "/s2s/ws_evil",
        "/s2s/ws/extra",
        "/s2s/ws/../ws",
        "/s2s/./ws",
        "/s2s//ws",
        "/%732s/ws",
        "/s2s%2fws",
    ];
    for raw_path in blocked_paths {
        let req = Request::builder()
            .uri(raw_path)
            .header("connection", "Upgrade")
            .header("upgrade", "websocket")
            .header("sec-websocket-version", "13")
            .header("sec-websocket-key", "dGhlIHNhbXBsZSBub25jZQ==")
            .body(Body::empty())
            .unwrap();
        let response = app.http.call_oneshot(req).await;
        assert_eq!(
            response.status(),
            StatusCode::FORBIDDEN,
            "path `{raw_path}` must not bypass websocket origin check"
        );
    }
    assert_eq!(origin_rejects(&app), blocked_paths.len() as u64);

    server.abort();
    app.manager.shutdown().await.unwrap();
}
