//! Handler panic 捕获、`Expect: 100-continue`、冲突帧头拒绝、OPTIONS 基础分发与客户端断连取消快照。

use crate::{
    no_redirect_client, parse_raw_response, raw_exchange, start_snapshot_app, CancelTracker,
};
use kxed::http::TrailingSlashPolicy;
use kxed::serde_json::Value;
use kxed_core::testing::EVENT_LIMIT;
use reqwest::header;
use std::sync::atomic::Ordering;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

async fn read_one_http_response(stream: &mut TcpStream) -> Vec<u8> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 1024];
    tokio::time::timeout(EVENT_LIMIT, async {
        loop {
            let n = stream.read(&mut chunk).await.expect("read");
            assert!(n > 0, "unexpected EOF before complete HTTP response");
            buf.extend_from_slice(&chunk[..n]);
            let Some(head_end) = buf.windows(4).position(|w| w == b"\r\n\r\n") else {
                continue;
            };
            let head = String::from_utf8_lossy(&buf[..head_end]);
            let content_len = head
                .lines()
                .find_map(|line| {
                    let (name, value) = line.split_once(':')?;
                    name.trim()
                        .eq_ignore_ascii_case("content-length")
                        .then(|| value.trim().parse::<usize>().ok())
                        .flatten()
                })
                .unwrap_or(0);
            if buf.len() >= head_end + 4 + content_len {
                return;
            }
        }
    })
    .await
    .expect("HTTP response in time");
    buf
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn handler_panic_returns_500_without_breaking_keep_alive_connection() {
    let running = start_snapshot_app(TrailingSlashPolicy::Strict, &[], None).await;
    let addr = running.http_addr();

    let mut stream = TcpStream::connect(addr).await.expect("connect");
    let first =
        format!("GET /api/panic HTTP/1.1\r\nHost: {addr}\r\nConnection: keep-alive\r\n\r\n");
    stream.write_all(first.as_bytes()).await.expect("write 1");
    let panic_resp = parse_raw_response(&read_one_http_response(&mut stream).await);
    assert_eq!(panic_resp.status, 500);
    assert!(
        panic_resp
            .headers
            .get("content-type")
            .is_some_and(|ct| ct.starts_with("application/json")),
        "{:?}",
        panic_resp.headers
    );
    let body: Value = serde_json::from_str(&panic_resp.body).expect("500 json body");
    assert_eq!(body["error"], "app_error", "{body}");
    assert_eq!(body["status"], 500, "{body}");
    assert!(!panic_resp.body.contains("snapshot boom"), "{body}");

    // 复用同一条 TCP 连接发起后续请求，验证 panic 不会中断连接或影响后续服务。
    let second = format!("GET /api/items/99 HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n");
    stream.write_all(second.as_bytes()).await.expect("write 2");
    let next_resp = parse_raw_response(&read_one_http_response(&mut stream).await);
    assert_eq!(next_resp.status, 200);
    assert_eq!(next_resp.body, "99");

    running.shutdown().await.expect("shutdown");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn expect_100_continue_and_conflicting_framing_headers_match_golden_contract() {
    let running = start_snapshot_app(TrailingSlashPolicy::Strict, &[], None).await;
    let addr = running.http_addr();

    let mut stream = TcpStream::connect(addr).await.expect("connect");
    let head = format!(
        "POST /api/raw HTTP/1.1\r\nHost: {addr}\r\nContent-Length: 5\r\nExpect: 100-continue\r\nConnection: close\r\n\r\n"
    );
    stream.write_all(head.as_bytes()).await.expect("write head");

    let mut interim = Vec::new();
    let mut buf = [0u8; 128];
    tokio::time::timeout(EVENT_LIMIT, async {
        while !interim.windows(4).any(|w| w == b"\r\n\r\n") {
            let n = stream.read(&mut buf).await.expect("read 100");
            assert!(n > 0, "EOF before 100 Continue");
            interim.extend_from_slice(&buf[..n]);
        }
    })
    .await
    .expect("100 Continue in time");
    let interim_text = String::from_utf8_lossy(&interim);
    assert!(
        interim_text.starts_with("HTTP/1.1 100 Continue\r\n\r\n"),
        "{interim_text:?}"
    );

    stream.write_all(b"hello").await.expect("write body");
    let mut rest = Vec::new();
    let _ = tokio::time::timeout(EVENT_LIMIT, stream.read_to_end(&mut rest))
        .await
        .expect("final response in time");
    let final_resp = parse_raw_response(&rest);
    assert_eq!(final_resp.status, 200);
    assert_eq!(final_resp.body, "5");

    let dup_cl = raw_exchange(
        addr,
        format!(
            "POST /api/raw HTTP/1.1\r\nHost: {addr}\r\nContent-Length: 5\r\nContent-Length: 6\r\nConnection: close\r\n\r\nhello"
        )
        .as_bytes(),
    )
    .await;
    assert_eq!(dup_cl.status, 400);

    let cl_and_te = raw_exchange(
        addr,
        format!(
            "POST /api/raw HTTP/1.1\r\nHost: {addr}\r\nContent-Length: 5\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n0\r\n\r\n"
        )
        .as_bytes(),
    )
    .await;
    // hyper 1.x 服务端默认行为快照：重复且冲突的 Content-Length 立即 400；
    // 同时携带 Content-Length 与 Transfer-Encoding: chunked 时按 RFC 9112 优先按 chunked 帧解析（body="0"）。
    assert_eq!(cl_and_te.status, 200);
    assert_eq!(cl_and_te.body, "0");

    running.shutdown().await.expect("shutdown");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn options_routing_and_client_disconnect_cancellation_match_golden_contract() {
    let tracker = CancelTracker::new();
    let running = start_snapshot_app(TrailingSlashPolicy::Strict, &[], Some(tracker.clone())).await;
    let addr = running.http_addr();
    let base = format!("http://{addr}");
    let client = no_redirect_client();

    let explicit_opt = client
        .request(reqwest::Method::OPTIONS, format!("{base}/api/opt"))
        .send()
        .await
        .expect("explicit options");
    assert_eq!(explicit_opt.status(), 200);
    assert_eq!(explicit_opt.text().await.expect("opt body"), "options-ok");

    let unhandled_opt = client
        .request(reqwest::Method::OPTIONS, format!("{base}/api/items/1"))
        .send()
        .await
        .expect("unhandled options");
    assert_eq!(unhandled_opt.status(), 405);
    assert_eq!(unhandled_opt.headers()[header::ALLOW], "GET,HEAD");

    let mut stream = TcpStream::connect(addr).await.expect("connect");
    let req = format!("GET /api/slow-drop HTTP/1.1\r\nHost: {addr}\r\n\r\n");
    stream.write_all(req.as_bytes()).await.expect("write");

    tokio::time::timeout(EVENT_LIMIT, tracker.entered.notified())
        .await
        .expect("handler entered");
    drop(stream);

    tokio::time::timeout(EVENT_LIMIT, tracker.dropped_notify.notified())
        .await
        .expect("handler future dropped after client disconnect");
    assert!(tracker.dropped.load(Ordering::Acquire));

    running.shutdown().await.expect("shutdown");
}
