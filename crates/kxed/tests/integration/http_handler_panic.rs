//! 普通 HTTP handler 与它返回的流式响应体 panic 时，与 WS/TCP/UDP/dispatch 一样收口并计数。

use futures_util::StreamExt;
use kxed::axum::body::Body;
use kxed::prelude::*;
use std::net::SocketAddr;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

async fn get(addr: SocketAddr, path: &str) -> String {
    let mut stream = tokio::net::TcpStream::connect(addr).await.expect("connect");
    let request = format!("GET {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n");
    stream
        .write_all(request.as_bytes())
        .await
        .expect("HTTP request");
    let mut response = Vec::new();
    // 流式响应体中途失败时服务端只能断开连接，读到的是没有结束块的截断响应。
    let _ = tokio::time::timeout(Duration::from_secs(10), stream.read_to_end(&mut response))
        .await
        .expect("HTTP response in time");
    String::from_utf8_lossy(&response).into_owned()
}

fn handler_panics(metrics: &str) -> u64 {
    metrics
        .lines()
        .find_map(|line| {
            line.strip_prefix("kxed_handler_panic_total ")?
                .trim()
                .parse()
                .ok()
        })
        .expect("kxed_handler_panic_total is exported")
}

fn explode(fuse: bool) -> &'static str {
    if fuse {
        panic!("http handler fuse");
    }
    "unreachable"
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_panicking_http_handler_answers_500_and_is_counted() {
    let running = App::new()
        .runtime_config(RuntimeConfig::ephemeral().expect("runtime config"))
        .http_bind("127.0.0.1:0".parse().unwrap())
        .routes(|router| {
            router.get("/explode", || async { explode(true) });
            router.get("/stream", || async {
                let first = futures_util::stream::iter([Ok::<_, std::io::Error>("first")]);
                let fuse = futures_util::stream::once(async { Ok(explode(true)) });
                Body::from_stream(first.chain(fuse))
            });
            router.get("/alive", || async { "alive" });
        })
        .start()
        .await
        .expect("start");
    let exploded = get(running.http, "/explode").await;
    let after_handler = get(running.http, "/metrics").await;
    let streamed = get(running.http, "/stream").await;
    let alive = get(running.http, "/alive").await;
    let after_body = get(running.http, "/metrics").await;
    running.shutdown().await.expect("shutdown");

    assert!(exploded.starts_with("HTTP/1.1 500"), "{exploded:?}");
    assert_eq!(handler_panics(&after_handler), 1);
    assert!(!streamed.ends_with("\r\n0\r\n\r\n"), "{streamed:?}");
    assert!(alive.starts_with("HTTP/1.1 200"), "{alive:?}");
    assert_eq!(handler_panics(&after_body), 2);
}

struct DropFuse;

impl Drop for DropFuse {
    fn drop(&mut self) {
        panic!("response body drop fuse");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_panicking_response_body_drop_is_counted_inside_the_handler_scope() {
    let running = App::new()
        .runtime_config(RuntimeConfig::ephemeral().expect("runtime config"))
        .http_bind("127.0.0.1:0".parse().unwrap())
        .routes(|router| {
            router.get("/drop", || async {
                let fuse = DropFuse;
                let chunks = futures_util::stream::iter([Ok::<_, std::io::Error>("first")]);
                Body::from_stream(chunks.map(move |chunk| {
                    let _fuse = &fuse;
                    chunk
                }))
            });
            router.get("/alive", || async { "alive" });
        })
        .start()
        .await
        .expect("start");
    let before = get(running.http, "/metrics").await;
    let dropped = get(running.http, "/drop").await;
    let alive = get(running.http, "/alive").await;
    let after = get(running.http, "/metrics").await;
    running.shutdown().await.expect("shutdown");

    assert!(dropped.starts_with("HTTP/1.1 200"), "{dropped:?}");
    assert!(alive.starts_with("HTTP/1.1 200"), "{alive:?}");
    assert_eq!(handler_panics(&after), handler_panics(&before) + 1);
}
