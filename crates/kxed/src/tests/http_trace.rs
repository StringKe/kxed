use super::http_shutdown::{http_shutdown_runtime, read_until, serve_probe_http};
use super::*;
use crate::protocol::test_support::{Capture, CapturedEvent};

const TRACE_ID: &str = "4bf92f3577b34da6a3ce929d0e0e4736";

async fn explode(addr: SocketAddr) -> String {
    let mut client = tokio::net::TcpStream::connect(addr).await.expect("connect");
    let request = format!(
        "GET /explode HTTP/1.1\r\nHost: {addr}\r\nx-request-id: lb-42\r\ntraceparent: 00-{TRACE_ID}-00f067aa0ba902b7-01\r\nConnection: close\r\n\r\n"
    );
    tokio::io::AsyncWriteExt::write_all(&mut client, request.as_bytes())
        .await
        .expect("request");
    read_until(&mut client, "\r\n\r\n").await
}

fn with_message<'a>(events: &'a [CapturedEvent], message: &str) -> Vec<&'a CapturedEvent> {
    events
        .iter()
        .filter(|event| event.fields.get("message").map(String::as_str) == Some(message))
        .collect()
}

fn fuse() -> &'static str {
    panic!("http trace fuse")
}

/// 跨副本排障要靠日志里的 request id 与上游 trace id 把一次请求串起来。
#[tokio::test]
async fn a_panicking_handler_logs_inside_its_request_span_and_5xx_warnings_are_windowed() {
    let (capture, events) = Capture::new();
    let _subscriber = tracing::subscriber::set_default(capture);
    kxed_core::testing::pin_callsite_interest();
    let runtime = http_shutdown_runtime().await;
    let router = AxumRouter::new().route("/explode", axum::routing::get(|| async { fuse() }));
    let addr = serve_probe_http(&runtime, router).await;

    let first = explode(addr).await;
    let second = explode(addr).await;
    assert!(first.starts_with("HTTP/1.1 500"), "{first}");
    assert!(first.contains("x-request-id: lb-42"), "{first}");
    assert!(second.starts_with("HTTP/1.1 500"), "{second}");
    runtime.shutdown().await.expect("shutdown");

    let events = events.lock().clone();
    let panics = with_message(&events, "handler panicked");
    assert_eq!(panics.len(), 2);
    let panic = panics[0];
    assert_eq!(panic.level, tracing::Level::ERROR);
    assert_eq!(
        panic.fields.get("request_id").map(String::as_str),
        Some("lb-42")
    );
    let (_, span) = panic
        .spans
        .iter()
        .find(|(name, _)| name == "http_request")
        .expect("the panic is logged inside the request span");
    assert_eq!(span.get("trace_id").map(String::as_str), Some(TRACE_ID));
    assert_eq!(span.get("request_id").map(String::as_str), Some("lb-42"));

    let warnings = with_message(&events, "HTTP request ended with a server error");
    assert_eq!(warnings.len(), 1, "one 5xx warning per window");
}

async fn get(addr: SocketAddr, path: &str) -> String {
    let mut client = tokio::net::TcpStream::connect(addr).await.expect("connect");
    let request = format!("GET {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n");
    tokio::io::AsyncWriteExt::write_all(&mut client, request.as_bytes())
        .await
        .expect("request");
    read_until(&mut client, "\r\n\r\n").await
}

/// 业务 handler 返回的 5xx 每个路由各写一条 warn，带 code 不带 message；4xx 不写。
#[tokio::test]
async fn business_server_errors_are_logged_per_route_without_their_message() {
    let (capture, events) = Capture::new();
    let _subscriber = tracing::subscriber::set_default(capture);
    kxed_core::testing::pin_callsite_interest();
    let runtime = http_shutdown_runtime().await;
    let failing = || async {
        let status = StatusCode::INTERNAL_SERVER_ERROR;
        Err::<(), _>(AppErr::new(status, "card 4111 declined").with_code("billing_down"))
    };
    let router = AxumRouter::new()
        .route("/billing", axum::routing::get(failing))
        .route("/report", axum::routing::get(failing))
        .route(
            "/missing",
            axum::routing::get(|| async {
                Err::<(), _>(AppErr::new(StatusCode::NOT_FOUND, "card 4111 missing"))
            }),
        );
    let addr = serve_probe_http(&runtime, router).await;

    for path in ["/billing", "/billing", "/report", "/missing"] {
        get(addr, path).await;
    }
    runtime.shutdown().await.expect("shutdown");

    let events = events.lock().clone();
    let warnings = with_message(&events, "HTTP request ended with a server error");
    let routes: Vec<_> = warnings
        .iter()
        .map(|event| event.fields.get("route").cloned().unwrap_or_default())
        .collect();
    assert_eq!(
        routes,
        ["/billing", "/report"],
        "one warning per route and window, none for 4xx"
    );
    for warning in &warnings {
        assert_eq!(
            warning.fields.get("code").map(String::as_str),
            Some("billing_down")
        );
        assert_eq!(
            warning.fields.get("status").map(String::as_str),
            Some("500")
        );
        assert!(warning.fields.contains_key("request_id"));
        assert!(warning.fields.values().all(|value| !value.contains("4111")));
    }
}
