//! `server.http.max_in_flight_body_bytes`：已读入、尚未随请求结束的请求体合计受进程预算约束，
//! 超出的请求得到 503 与 code `request_body_budget_exhausted`，持有预算的请求结束后预算归还。

use kxed::prelude::*;
use kxed_core::testing::EVENT_LIMIT;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::Semaphore;

const BODY: usize = 2048;

async fn start(arrived: Arc<AtomicUsize>, gate: Arc<Semaphore>) -> Running {
    let mut loader = ConfigLoader::testing();
    for (path, value) in [
        ("fabric.cluster.bind", "127.0.0.1:0"),
        ("fabric.gossip.bind", "127.0.0.1:0"),
        ("tasks.storage.url", "sqlite::memory:"),
    ] {
        loader = loader.with_override(path, value).expect("override");
    }
    for (path, value) in [
        ("server.http.max_body_bytes", BODY),
        ("server.http.grpc.max_message_bytes", BODY),
        ("server.http.max_in_flight_body_bytes", 2 * BODY),
    ] {
        loader = loader.with_override(path, value).expect("override");
    }
    let config = RuntimeConfig::from_repository(loader.load().expect("load")).expect("config");
    App::new()
        .runtime_config(config)
        .http_bind("127.0.0.1:0".parse().unwrap())
        .routes(|router| {
            router.post("/hold", move |body: Bytes| async move {
                arrived.fetch_add(1, Ordering::SeqCst);
                let _passed = gate.acquire().await.expect("gate");
                body.len().to_string()
            });
            router.get("/ping", || async { "pong" });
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
    // 服务端可能在读完之前就应答并关闭，写失败不算测试失败。
    let _ = stream.write_all(&body).await;
    let mut response = Vec::new();
    tokio::time::timeout(EVENT_LIMIT, stream.read_to_end(&mut response))
        .await
        .expect("the server must answer and close")
        .expect("read response");
    String::from_utf8_lossy(&response).into_owned()
}

async fn post(addr: SocketAddr) -> String {
    let head = format!(
        "POST /hold HTTP/1.1\r\nHost: {addr}\r\nContent-Length: {BODY}\r\nConnection: close\r\n\r\n"
    );
    exchange(addr, head, vec![b'x'; BODY]).await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn bodies_beyond_the_process_budget_answer_503_until_held_bodies_finish() {
    let arrived = Arc::new(AtomicUsize::new(0));
    let gate = Arc::new(Semaphore::new(0));
    let running = start(arrived.clone(), gate.clone()).await;
    let addr = running.http;
    let holders = (0..2).map(|_| tokio::spawn(post(addr))).collect::<Vec<_>>();
    tokio::time::timeout(EVENT_LIMIT, async {
        while arrived.load(Ordering::SeqCst) < 2 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("both handlers hold a full body");

    let refused = post(addr).await;
    assert!(refused.starts_with("HTTP/1.1 503"), "{refused:?}");
    assert!(
        refused.contains("request_body_budget_exhausted"),
        "{refused:?}"
    );
    let head = format!("GET /ping HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n");
    let ping = exchange(addr, head, Vec::new()).await;
    assert!(
        ping.starts_with("HTTP/1.1 200"),
        "requests without a body are unaffected: {ping:?}"
    );

    gate.add_permits(16);
    for holder in holders {
        let held = holder.await.expect("holder task");
        assert!(held.starts_with("HTTP/1.1 200"), "{held:?}");
    }
    let accepted = post(addr).await;
    running.shutdown().await.expect("shutdown");
    assert!(accepted.starts_with("HTTP/1.1 200"), "{accepted:?}");
    assert!(accepted.ends_with(&BODY.to_string()), "{accepted:?}");
}
