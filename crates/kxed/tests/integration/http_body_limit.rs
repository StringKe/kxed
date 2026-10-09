//! 未注册 SecurityPlugin 时，`server.http.max_body_bytes` 同时约束 extractor 与直接读 `Body` 流的 handler。

use kxed::axum::extract::Request;
use kxed::prelude::*;
use kxed_core::testing::EVENT_LIMIT;
use std::net::SocketAddr;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

async fn start(max_body_bytes: usize) -> Running {
    start_with(max_body_bytes, None).await
}

async fn start_with(max_body_bytes: usize, grpc_max_message_bytes: Option<usize>) -> Running {
    let repository = ConfigLoader::testing()
        .with_override("fabric.cluster.bind", "127.0.0.1:0")
        .and_then(|loader| loader.with_override("fabric.gossip.bind", "127.0.0.1:0"))
        .and_then(|loader| loader.with_override("tasks.storage.url", "sqlite::memory:"))
        .and_then(|loader| loader.with_override("server.http.max_body_bytes", max_body_bytes))
        .and_then(|loader| match grpc_max_message_bytes {
            Some(limit) => loader.with_override("server.http.grpc.max_message_bytes", limit),
            None => Ok(loader),
        })
        .and_then(|loader| loader.load())
        .expect("config repository");
    App::new()
        .runtime_config(RuntimeConfig::from_repository(repository).expect("runtime config"))
        .http_bind("127.0.0.1:0".parse().unwrap())
        .routes(|router| {
            router.post(
                "/bytes",
                |body: Bytes| async move { body.len().to_string() },
            );
            router.post("/stream", |request: Request| async move {
                match kxed::axum::body::to_bytes(request.into_body(), usize::MAX).await {
                    Ok(body) => body.len().to_string(),
                    Err(_) => "read failed".to_owned(),
                }
            });
        })
        .start()
        .await
        .expect("start")
}

async fn exchange(addr: SocketAddr, head: String, body: Vec<u8>) -> String {
    let mut stream = TcpStream::connect(addr).await.expect("connect");
    stream
        .write_all(head.as_bytes())
        .await
        .expect("request head");
    // 服务端可能在读完之前就回 413 并关闭，写失败不算测试失败。
    let _ = stream.write_all(&body).await;
    let mut response = Vec::new();
    let _ = tokio::time::timeout(EVENT_LIMIT, stream.read_to_end(&mut response))
        .await
        .expect("the server must answer and close");
    String::from_utf8_lossy(&response).into_owned()
}

async fn post_sized(addr: SocketAddr, path: &str, len: usize) -> String {
    let head = format!(
        "POST {path} HTTP/1.1\r\nHost: {addr}\r\nContent-Length: {len}\r\nConnection: close\r\n\r\n"
    );
    exchange(addr, head, vec![b'x'; len]).await
}

async fn post_grpc(addr: SocketAddr, len: usize) -> String {
    let head = format!(
        "POST /stream HTTP/1.1\r\nHost: {addr}\r\nContent-Type: application/grpc+proto\r\nContent-Length: {len}\r\nConnection: close\r\n\r\n"
    );
    exchange(addr, head, vec![b'x'; len]).await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn grpc_requests_are_bounded_by_the_grpc_message_limit() {
    let running = start_with(1024, Some(2048)).await;
    let grpc_within = post_grpc(running.http, 2048).await;
    let grpc_over = post_grpc(running.http, 2049).await;
    let plain_over = post_sized(running.http, "/stream", 2048).await;
    running.shutdown().await.expect("shutdown");

    assert!(grpc_within.starts_with("HTTP/1.1 200"), "{grpc_within:?}");
    assert!(grpc_within.ends_with("2048"), "{grpc_within:?}");
    assert!(grpc_over.starts_with("HTTP/1.1 413"), "{grpc_over:?}");
    assert!(plain_over.starts_with("HTTP/1.1 413"), "{plain_over:?}");
}

async fn post_chunked(addr: SocketAddr, path: &str, len: usize) -> String {
    let head = format!(
        "POST {path} HTTP/1.1\r\nHost: {addr}\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n"
    );
    let mut body = Vec::new();
    for chunk in vec![b'x'; len].chunks(256) {
        body.extend_from_slice(format!("{:x}\r\n", chunk.len()).as_bytes());
        body.extend_from_slice(chunk);
        body.extend_from_slice(b"\r\n");
    }
    body.extend_from_slice(b"0\r\n\r\n");
    exchange(addr, head, body).await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_declared_length_over_the_limit_answers_413() {
    let running = start(1024).await;
    let response = post_sized(running.http, "/stream", 1025).await;
    let within = post_sized(running.http, "/stream", 1024).await;
    running.shutdown().await.expect("shutdown");

    assert!(response.starts_with("HTTP/1.1 413"), "{response:?}");
    assert!(
        response.contains("server.http.max_body_bytes"),
        "{response:?}"
    );
    assert!(within.starts_with("HTTP/1.1 200"), "{within:?}");
    assert!(within.ends_with("1024"), "{within:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_chunked_body_streamed_past_the_limit_answers_413() {
    let running = start(1024).await;
    let streamed = post_chunked(running.http, "/stream", 4096).await;
    let extracted = post_chunked(running.http, "/bytes", 4096).await;
    let within = post_chunked(running.http, "/stream", 1000).await;
    running.shutdown().await.expect("shutdown");

    assert!(streamed.starts_with("HTTP/1.1 413"), "{streamed:?}");
    assert!(extracted.starts_with("HTTP/1.1 413"), "{extracted:?}");
    assert!(within.starts_with("HTTP/1.1 200"), "{within:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn extractors_follow_a_limit_above_the_axum_default() {
    let limit = 3 * 1024 * 1024;
    let running = start(limit).await;
    let accepted = post_sized(running.http, "/bytes", limit).await;
    running.shutdown().await.expect("shutdown");

    assert!(
        accepted.starts_with("HTTP/1.1 200"),
        "{}",
        &accepted[..accepted.len().min(200)]
    );
    assert!(accepted.ends_with(&limit.to_string()), "{accepted:?}");
}
