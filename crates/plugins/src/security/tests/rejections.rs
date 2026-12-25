use super::support::{TestApp, repository, secured};
use crate::security::{SecurityMetrics, SecurityRejectReason};
use futures_util::{SinkExt, StreamExt};
use kxed_core::http::header::{CONTENT_LENGTH, ORIGIN};
use kxed_core::http::ws::{
    CloseFrame, Utf8Bytes, WebSocket, WsError, WsMessage, WsUpgrade, WsUpgradeDriver,
};
use kxed_core::http::{
    Body, Bytes, ConnectInfo, HeaderValue, Method, Request, Router, StatusCode, get, header, post,
    to_bytes,
};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::net::SocketAddr;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::oneshot;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::protocol::{
    CloseFrame as TungsteniteCloseFrame, Role, WebSocketConfig,
};
use tokio_tungstenite::tungstenite::{Error as TungsteniteError, Message};

fn metrics(app: &TestApp) -> std::sync::Arc<SecurityMetrics> {
    app.manager.app_state().get::<SecurityMetrics>().unwrap()
}

fn counts(metrics: &SecurityMetrics) -> BTreeMap<&'static str, u64> {
    SecurityRejectReason::ALL
        .into_iter()
        .map(|reason| (reason.as_str(), metrics.reject_total(reason)))
        .filter(|(_, count)| *count > 0)
        .collect()
}

fn only(reason: &'static str) -> BTreeMap<&'static str, u64> {
    BTreeMap::from([(reason, 1)])
}

async fn expect_status(
    overrides: &[(&str, Value)],
    routes: Router,
    request: Request<Body>,
    status: StatusCode,
) -> BTreeMap<&'static str, u64> {
    let mut app = secured(repository(overrides), routes, None).await;
    let response = app.http.call_oneshot(request).await;
    assert_eq!(response.status(), status);
    let counts = counts(&metrics(&app));
    app.manager.shutdown().await.unwrap();
    counts
}

fn get_root() -> Request<Body> {
    Request::builder().uri("/").body(Body::empty()).unwrap()
}

fn ok_routes() -> Router {
    Router::new().route("/", get(|| async { "ok" }))
}

#[tokio::test]
async fn every_reason_renders_at_zero_before_the_first_rejection() {
    let mut app = secured(repository(&[]), ok_routes(), None).await;
    let metrics = metrics(&app);
    assert_eq!(metrics.render_metrics(), SecurityMetrics::idle_metrics());
    let text = metrics.render_metrics();
    assert!(
        text.starts_with("# HELP kxed_security_reject_total "),
        "{text}"
    );
    for reason in SecurityRejectReason::ALL {
        let series = format!(
            "kxed_security_reject_total{{reason=\"{}\"}} 0\n",
            reason.as_str()
        );
        assert!(text.contains(&series), "{series} missing from\n{text}");
    }
    app.manager.shutdown().await.unwrap();
}

#[tokio::test]
async fn rate_limit_rejections_are_counted() {
    let overrides = [
        ("security.rate_limit.requests_per_second", json!(1)),
        ("security.rate_limit.burst", json!(1)),
    ];
    let mut app = secured(repository(&overrides), ok_routes(), None).await;
    let first = app.http.call_oneshot(get_root()).await;
    assert_eq!(first.status(), StatusCode::OK);
    let limited = app.http.call_oneshot(get_root()).await;
    assert_eq!(limited.status(), StatusCode::TOO_MANY_REQUESTS);
    let metrics = metrics(&app);
    assert_eq!(counts(&metrics), only("rate_limit"));
    let text = metrics.render_metrics();
    assert!(
        text.contains("kxed_security_reject_total{reason=\"rate_limit\"} 1\n"),
        "{text}"
    );
    app.manager.shutdown().await.unwrap();
}

#[tokio::test]
async fn body_limit_rejections_are_counted() {
    let routes = Router::new().route("/", post(|_: Bytes| async { "accepted" }));
    let oversized = Request::builder()
        .method(Method::POST)
        .uri("/")
        .header(CONTENT_LENGTH, "5")
        .body(Body::from("12345"))
        .unwrap();
    let counts = expect_status(
        &[("security.max_body_bytes", json!(4))],
        routes,
        oversized,
        StatusCode::PAYLOAD_TOO_LARGE,
    )
    .await;
    assert_eq!(counts, only("body_limit"));
}

#[tokio::test]
async fn body_limit_hit_while_reading_an_unsized_body_is_counted() {
    let routes = Router::new().route("/", post(|_: Bytes| async { "accepted" }));
    let unsized_body = Request::builder()
        .method(Method::POST)
        .uri("/")
        .body(Body::from("12345"))
        .unwrap();
    let counts = expect_status(
        &[("security.max_body_bytes", json!(4))],
        routes,
        unsized_body,
        StatusCode::PAYLOAD_TOO_LARGE,
    )
    .await;
    assert_eq!(counts, only("body_limit"));
}

#[tokio::test]
async fn handler_payload_too_large_is_not_a_security_rejection() {
    let routes = Router::new().route(
        "/",
        post(|_: Bytes| async { (StatusCode::PAYLOAD_TOO_LARGE, "task payload too large") }),
    );
    let within_limit = Request::builder()
        .method(Method::POST)
        .uri("/")
        .header(CONTENT_LENGTH, "3")
        .body(Body::from("123"))
        .unwrap();
    let counts = expect_status(
        &[("security.max_body_bytes", json!(4))],
        routes,
        within_limit,
        StatusCode::PAYLOAD_TOO_LARGE,
    )
    .await;
    assert_eq!(counts, BTreeMap::new());
}

#[tokio::test]
async fn unusable_forwarded_headers_are_counted_even_with_a_proxy_peer_address() {
    let overrides = [("security.trusted_proxy.policy", json!("forwarded_headers"))];
    for forwarded_for in [None, Some("unknown"), Some("proxy.internal")] {
        let mut request = get_root();
        if let Some(value) = forwarded_for {
            request
                .headers_mut()
                .insert("x-forwarded-for", value.parse().unwrap());
        }
        let peer = SocketAddr::from(([10, 0, 0, 1], 443));
        request.extensions_mut().insert(ConnectInfo(peer));
        let counts = expect_status(
            &overrides,
            ok_routes(),
            request,
            StatusCode::SERVICE_UNAVAILABLE,
        )
        .await;
        assert_eq!(counts, only("forwarded_header"), "{forwarded_for:?}");
    }
}

fn to_tungstenite(msg: WsMessage) -> Message {
    match msg {
        WsMessage::Text(text) => Message::Text(text.as_str().to_owned().into()),
        WsMessage::Binary(bytes) => Message::Binary(bytes),
        WsMessage::Ping(bytes) => Message::Ping(bytes),
        WsMessage::Pong(bytes) => Message::Pong(bytes),
        WsMessage::Close(frame) => Message::Close(frame.map(|f| TungsteniteCloseFrame {
            code: f.code.into(),
            reason: f.reason.as_str().to_owned().into(),
        })),
    }
}

fn from_tungstenite(msg: Message) -> Option<WsMessage> {
    match msg {
        Message::Text(text) => Some(WsMessage::Text(Utf8Bytes::from(text.as_str().to_owned()))),
        Message::Binary(bytes) => Some(WsMessage::Binary(bytes)),
        Message::Ping(bytes) => Some(WsMessage::Ping(bytes)),
        Message::Pong(bytes) => Some(WsMessage::Pong(bytes)),
        Message::Close(frame) => Some(WsMessage::Close(frame.map(|f| CloseFrame {
            code: u16::from(f.code),
            reason: Utf8Bytes::from(f.reason.as_str().to_owned()),
        }))),
        Message::Frame(_) => None,
    }
}

fn map_ws_error(err: TungsteniteError) -> WsError {
    match err {
        TungsteniteError::ConnectionClosed | TungsteniteError::AlreadyClosed => WsError::Closed,
        other => WsError::Other(other.to_string()),
    }
}

async fn serve_ws_router(listener: TcpListener, router: Router) {
    let service = router.into_service();
    while let Ok((mut stream, peer)) = listener.accept().await {
        let service = service.clone();
        tokio::spawn(async move {
            let (mut buf, mut tmp) = (Vec::with_capacity(4096), [0u8; 4096]);
            let end = loop {
                if let Some(p) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                    break p;
                }
                let Ok(n) = stream.read(&mut tmp).await else {
                    return;
                };
                if n == 0 {
                    return;
                }
                buf.extend_from_slice(&tmp[..n]);
            };
            let Ok(head) = std::str::from_utf8(&buf[..end]) else {
                return;
            };
            let mut lines = head.split("\r\n");
            let mut parts = lines.next().unwrap_or("").split_whitespace();
            let (Some(m), Some(target)) = (parts.next(), parts.next()) else {
                return;
            };
            let Ok(method) = Method::from_bytes(m.as_bytes()) else {
                return;
            };
            let mut builder = Request::builder().method(method).uri(target);
            for (k, v) in lines.filter_map(|l| l.split_once(':')) {
                builder = builder.header(k.trim(), v.trim());
            }
            let Ok(mut req) = builder.body(Body::empty()) else {
                return;
            };
            req.extensions_mut().insert(ConnectInfo(peer));
            let (upgrade_tx, upgrade_rx) = oneshot::channel::<TcpStream>();
            req.extensions_mut()
                .insert(WsUpgradeDriver::new(move |config, callback| {
                    tokio::spawn(async move {
                        let Ok(upgraded) = upgrade_rx.await else {
                            return;
                        };
                        let ws_config = WebSocketConfig::default()
                            .max_message_size(Some(config.max_message_size))
                            .max_frame_size(Some(config.max_frame_size));
                        let ws = WebSocketStream::from_raw_socket(
                            upgraded,
                            Role::Server,
                            Some(ws_config),
                        )
                        .await;
                        let (sink, stream) = ws.split();
                        let mapped_sink = sink.sink_map_err(map_ws_error).with(|msg: WsMessage| {
                            std::future::ready(Ok::<_, WsError>(to_tungstenite(msg)))
                        });
                        let mapped_stream = stream.filter_map(|item| async move {
                            match item {
                                Ok(msg) => from_tungstenite(msg).map(Ok),
                                Err(err) => Some(Err(map_ws_error(err))),
                            }
                        });
                        callback(WebSocket::new(
                            Box::pin(mapped_sink),
                            Box::pin(mapped_stream),
                            config.selected_protocol,
                        ))
                        .await;
                    });
                }));
            let res = service.call(req).await;
            let status = res.status();
            let mut out = format!(
                "HTTP/1.1 {} {}\r\n",
                status.as_u16(),
                status.canonical_reason().unwrap_or("")
            )
            .into_bytes();
            if status == StatusCode::SWITCHING_PROTOCOLS {
                for (k, v) in res.headers() {
                    out.extend_from_slice(format!("{}: ", k.as_str()).as_bytes());
                    out.extend_from_slice(v.as_bytes());
                    out.extend_from_slice(b"\r\n");
                }
                out.extend_from_slice(b"\r\n");
                if stream.write_all(&out).await.is_ok() && stream.flush().await.is_ok() {
                    let _ = upgrade_tx.send(stream);
                }
                return;
            }
            let headers = res.headers().clone();
            let body_bytes = to_bytes(res.into_body(), usize::MAX)
                .await
                .unwrap_or_default();
            for (k, v) in &headers {
                if k == header::TRANSFER_ENCODING || k == header::CONNECTION {
                    continue;
                }
                out.extend_from_slice(format!("{}: ", k.as_str()).as_bytes());
                out.extend_from_slice(v.as_bytes());
                out.extend_from_slice(b"\r\n");
            }
            out.extend_from_slice(
                format!(
                    "content-length: {}\r\nconnection: close\r\n\r\n",
                    body_bytes.len()
                )
                .as_bytes(),
            );
            out.extend_from_slice(&body_bytes);
            let _ = stream.write_all(&out).await;
            let _ = stream.shutdown().await;
        });
    }
}

#[tokio::test]
async fn cross_origin_websocket_upgrades_are_counted() {
    let overrides = [(
        "security.cors.allow_origins",
        json!(["https://client.example"]),
    )];
    let websocket = Router::new().route(
        "/ws",
        get(|upgrade: WsUpgrade| async move {
            upgrade.on_upgrade(|socket| async move {
                let _ = socket.close().await;
            })
        }),
    );
    let mut app = secured(repository(&overrides), Router::new(), Some(websocket)).await;
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let ws_router = app.websocket.take().unwrap();
    let server = tokio::spawn(async move {
        serve_ws_router(listener, ws_router).await;
    });

    let mut evil_req = format!("ws://{addr}/ws").into_client_request().unwrap();
    evil_req
        .headers_mut()
        .insert(ORIGIN, HeaderValue::from_static("https://evil.example"));
    match tokio_tungstenite::connect_async(evil_req).await {
        Err(TungsteniteError::Http(resp)) => assert_eq!(resp.status(), StatusCode::FORBIDDEN),
        other => panic!("expected 403 for cross-origin websocket upgrade, got {other:?}"),
    }

    let mut allowed_req = format!("ws://{addr}/ws").into_client_request().unwrap();
    allowed_req
        .headers_mut()
        .insert(ORIGIN, HeaderValue::from_static("https://client.example"));
    let (mut socket, resp) = tokio_tungstenite::connect_async(allowed_req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::SWITCHING_PROTOCOLS);
    let _ = socket.next().await;

    assert_eq!(counts(&metrics(&app)), only("websocket_origin"));
    server.abort();
    app.manager.shutdown().await.unwrap();
}
