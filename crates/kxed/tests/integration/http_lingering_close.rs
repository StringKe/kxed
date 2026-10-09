//! 不读请求体就应答并关闭的连接，请求体晚到也不能让对端丢掉已经写出的响应。

use kxed::axum::http::StatusCode;
use kxed::prelude::*;
use kxed_core::testing::EVENT_LIMIT;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

const BODY_BYTES: usize = 64 * 1024;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_request_body_arriving_after_an_early_response_does_not_reset_the_connection() {
    let repository = ConfigLoader::testing()
        .with_override("fabric.cluster.bind", "127.0.0.1:0")
        .and_then(|loader| loader.with_override("fabric.gossip.bind", "127.0.0.1:0"))
        .and_then(|loader| loader.with_override("server.tcp.bind", "127.0.0.1:0"))
        .and_then(|loader| loader.with_override("server.udp.bind", "127.0.0.1:0"))
        .and_then(|loader| loader.with_override("tasks.storage.url", "sqlite::memory:"))
        .and_then(|loader| loader.load())
        .expect("config repository");
    let running = App::new()
        .runtime_config(RuntimeConfig::from_repository(repository).expect("runtime config"))
        .http_bind("127.0.0.1:0".parse().unwrap())
        .routes(|router| {
            router.post("/denied", || async { StatusCode::UNAUTHORIZED });
        })
        .start()
        .await
        .expect("start");
    let mut stream = TcpStream::connect(running.http).await.expect("connect");
    let head = format!(
        "POST /denied HTTP/1.1\r\nHost: {}\r\nConnection: close\r\nContent-Length: {BODY_BYTES}\r\n\r\n",
        running.http
    );
    stream
        .write_all(head.as_bytes())
        .await
        .expect("request head");
    // 等服务端写完响应并结束连接，请求体才开始发送。
    tokio::time::sleep(Duration::from_millis(300)).await;
    let sent = stream.write_all(&vec![b'x'; BODY_BYTES]).await;
    let mut response = Vec::new();
    let read = tokio::time::timeout(EVENT_LIMIT, stream.read_to_end(&mut response))
        .await
        .expect("the server must close the connection");
    running.shutdown().await.expect("shutdown");

    assert!(sent.is_ok(), "{sent:?}");
    assert!(read.is_ok(), "{read:?}");
    let response = String::from_utf8_lossy(&response);
    assert!(response.starts_with("HTTP/1.1 401"), "{response:?}");
}
