//! `server.http.handler_timeout`：handler 到返回响应头为止的期限，等待请求体的时间不计入，响应体不受约束。

use crate::transport_limits::{metric, transport_config};
use kxed::app::Running;
use kxed::axum::body::Body;
use kxed::axum::http::HeaderValue;
use kxed::axum::routing::{get, post};
use kxed::axum::Extension;
use kxed::prelude::*;
use kxed::serde_json::json;
use kxed_core::testing::EVENT_LIMIT;
use std::net::SocketAddr;
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const HANDLER_TIMEOUT: Duration = Duration::from_millis(200);
/// 比 handler 期限长 5 倍以上，响应时刻的上界才能取两者的几何中点。
const SLOW_HANDLER: Duration = Duration::from_secs(5);

async fn slow() -> &'static str {
    tokio::time::sleep(SLOW_HANDLER).await;
    "late"
}

async fn upload(body: Bytes) -> String {
    format!("received {}", body.len())
}

async fn stream() -> Body {
    let ticks = futures_util::stream::unfold(0_u8, |tick| async move {
        if tick == 10 {
            return None;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
        Some((Ok::<_, std::io::Error>(format!("tick-{tick}\n")), tick + 1))
    });
    Body::from_stream(ticks)
}

async fn rotate(Extension(slot): Extension<kxed_core::DeadlineSetCookie>) -> &'static str {
    slot.register(|| {
        Some(HeaderValue::from_static(
            "session=rotated; Path=/; HttpOnly",
        ))
    });
    tokio::time::sleep(Duration::from_secs(1)).await;
    "late"
}

async fn start() -> Running {
    App::new()
        .config(transport_config(&[(
            "server.http.handler_timeout",
            json!(format!("{}ms", HANDLER_TIMEOUT.as_millis())),
        )]))
        .axum_router(
            kxed::axum::Router::new()
                .route("/slow", get(slow))
                .route("/upload", post(upload))
                .route("/stream", get(stream))
                .route("/rotate", get(rotate)),
        )
        .start()
        .await
        .expect("start")
}

async fn exchange(addr: SocketAddr, head: &str, body_chunks: &[&[u8]]) -> String {
    let mut stream = tokio::net::TcpStream::connect(addr).await.expect("connect");
    stream.write_all(head.as_bytes()).await.expect("head");
    for chunk in body_chunks {
        tokio::time::sleep(Duration::from_millis(150)).await;
        stream.write_all(chunk).await.expect("body chunk");
    }
    let mut response = Vec::new();
    tokio::time::timeout(EVENT_LIMIT, stream.read_to_end(&mut response))
        .await
        .expect("response in time")
        .expect("response");
    String::from_utf8_lossy(&response).into_owned()
}

fn get_request(addr: SocketAddr, path: &str) -> String {
    format!("GET {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_handler_past_its_deadline_answers_504_and_closes_the_connection() {
    let running = start().await;
    let started = Instant::now();
    let response = exchange(running.http, &get_request(running.http, "/slow"), &[]).await;
    let elapsed = started.elapsed();
    let timeouts = metric(running.http, "kxed_http_handler_timeout_total").await;
    running.shutdown().await.expect("shutdown");

    assert!(response.starts_with("HTTP/1.1 504"), "{response}");
    assert!(
        elapsed < kxed_core::testing::geometric_midpoint(HANDLER_TIMEOUT, SLOW_HANDLER),
        "answered after {elapsed:?}"
    );
    let lower = response.to_ascii_lowercase();
    assert!(lower.contains("x-request-id: "), "{response}");
    assert!(lower.contains("connection: close"), "{response}");
    assert_eq!(timeouts, 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn waiting_for_the_request_body_does_not_count_against_the_handler() {
    let running = start().await;
    let addr = running.http;
    let head = format!(
        "POST /upload HTTP/1.1\r\nHost: {addr}\r\nContent-Length: 9\r\nConnection: close\r\n\r\n"
    );
    let response = exchange(addr, &head, &[b"abc", b"def", b"ghi"]).await;
    running.shutdown().await.expect("shutdown");
    assert!(response.starts_with("HTTP/1.1 200"), "{response}");
    assert!(response.ends_with("received 9"), "{response}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_streaming_body_outlives_the_handler_deadline() {
    let running = start().await;
    let response = exchange(running.http, &get_request(running.http, "/stream"), &[]).await;
    running.shutdown().await.expect("shutdown");
    assert!(response.starts_with("HTTP/1.1 200"), "{response}");
    assert!(response.contains("tick-9"), "{response}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_timed_out_handler_still_delivers_a_registered_session_cookie() {
    let running = start().await;
    let response = exchange(running.http, &get_request(running.http, "/rotate"), &[]).await;
    running.shutdown().await.expect("shutdown");
    assert!(response.starts_with("HTTP/1.1 504"), "{response}");
    assert!(
        response
            .to_ascii_lowercase()
            .contains("set-cookie: session=rotated"),
        "{response}"
    );
}
