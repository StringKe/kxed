//! 默认 feature 下慢速发送请求体与慢速读取响应体都不能无限期占住 request permit。

use kxed::axum::body::Body;
use kxed::prelude::*;
use std::net::SocketAddr;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

async fn start() -> Running {
    let repository = ConfigLoader::testing()
        .with_override("fabric.cluster.bind", "127.0.0.1:0")
        .and_then(|loader| loader.with_override("fabric.gossip.bind", "127.0.0.1:0"))
        .and_then(|loader| loader.with_override("server.tcp.bind", "127.0.0.1:0"))
        .and_then(|loader| loader.with_override("server.udp.bind", "127.0.0.1:0"))
        .and_then(|loader| loader.with_override("tasks.storage.url", "sqlite::memory:"))
        .and_then(|loader| loader.with_override("server.http.max_in_flight", 1))
        .and_then(|loader| loader.with_override("server.http.body_idle_timeout", "300ms"))
        .and_then(|loader| loader.with_override("server.http.body_timeout", "1s"))
        .and_then(|loader| loader.with_override("server.http.write_idle_timeout", "300ms"))
        .and_then(|loader| loader.load())
        .expect("config repository");
    App::new()
        .runtime_config(RuntimeConfig::from_repository(repository).expect("runtime config"))
        .http_bind("127.0.0.1:0".parse().unwrap())
        .routes(|router| {
            router.post(
                "/upload",
                |body: Bytes| async move { body.len().to_string() },
            );
            router.get("/alive", || async { "alive" });
            router.get("/flood", || async {
                let chunk = Bytes::from(vec![0_u8; 64 * 1024]);
                Body::from_stream(futures_util::stream::repeat_with(move || {
                    Ok::<_, std::io::Error>(chunk.clone())
                }))
            });
        })
        .start()
        .await
        .expect("start")
}

async fn read_response(stream: &mut TcpStream) -> String {
    let mut response = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(5), stream.read_to_end(&mut response))
        .await
        .expect("the server must answer and close within the body deadline");
    String::from_utf8_lossy(&response).into_owned()
}

async fn get(addr: SocketAddr, path: &str) -> String {
    let mut stream = TcpStream::connect(addr).await.expect("connect");
    let request = format!("GET {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n");
    stream.write_all(request.as_bytes()).await.expect("request");
    read_response(&mut stream).await
}

async fn post_head(addr: SocketAddr, length: usize) -> TcpStream {
    let mut stream = TcpStream::connect(addr).await.expect("connect");
    let head = format!("POST /upload HTTP/1.1\r\nHost: {addr}\r\nContent-Length: {length}\r\n\r\n");
    stream
        .write_all(head.as_bytes())
        .await
        .expect("request head");
    stream
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stalled_request_body_answers_408_and_frees_the_request_slot() {
    let running = start().await;
    let mut stalled = post_head(running.http, 10).await;
    stalled.write_all(b"x").await.expect("first body byte");
    let answered = read_response(&mut stalled).await;
    let alive = get(running.http, "/alive").await;
    running.shutdown().await.expect("shutdown");

    assert!(answered.starts_with("HTTP/1.1 408"), "{answered:?}");
    assert!(alive.starts_with("HTTP/1.1 200"), "{alive:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_trickled_request_body_is_bounded_by_the_total_deadline() {
    let running = start().await;
    let stream = post_head(running.http, 100).await;
    let (mut read, mut write) = stream.into_split();
    // 每 100ms 一个字节，始终在 300ms 空闲时限内，只有 1s 总时限能截住它。
    let trickle = tokio::spawn(async move {
        for _ in 0..100 {
            if write.write_all(b"x").await.is_err() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    });
    let mut response = Vec::new();
    let answered = tokio::time::timeout(Duration::from_secs(5), read.read_to_end(&mut response))
        .await
        .is_ok();
    trickle.abort();
    running.shutdown().await.expect("shutdown");

    let response = String::from_utf8_lossy(&response);
    assert!(answered, "a trickled body must not hold the request slot");
    assert!(response.starts_with("HTTP/1.1 408"), "{response:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_peer_that_stops_reading_the_response_releases_the_request_slot() {
    let running = start().await;
    let mut unread = TcpStream::connect(running.http).await.expect("connect");
    let request = format!("GET /flood HTTP/1.1\r\nHost: {}\r\n\r\n", running.http);
    unread.write_all(request.as_bytes()).await.expect("request");
    // 先确认 /flood 已占住唯一的 permit：否则 /alive 可能抢先成功，之后客户端持续读取，服务端永远写得动。
    let mut head = Vec::new();
    while !String::from_utf8_lossy(&head).contains("HTTP/1.1 200") {
        let mut chunk = [0_u8; 256];
        let read = unread.read(&mut chunk).await.expect("flood response head");
        assert!(
            read > 0,
            "the flood response closed before its head arrived"
        );
        head.extend_from_slice(&chunk[..read]);
    }

    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    let mut alive = get(running.http, "/alive").await;
    while !alive.starts_with("HTTP/1.1 200") && tokio::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(100)).await;
        alive = get(running.http, "/alive").await;
    }
    let mut drained = Vec::new();
    let closed = tokio::time::timeout(Duration::from_secs(10), unread.read_to_end(&mut drained))
        .await
        .is_ok();
    running.shutdown().await.expect("shutdown");

    assert!(alive.starts_with("HTTP/1.1 200"), "{alive:?}");
    assert!(
        closed,
        "the stalled connection must be closed by the server"
    );
}
