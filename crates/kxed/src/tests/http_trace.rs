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
