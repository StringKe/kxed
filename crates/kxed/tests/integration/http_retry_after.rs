//! 过载 503 带 `Retry-After: 1`：handler 返回 `Reject::Busy` 与 HTTP 请求名额耗尽的准入拒绝都一样。

use kxed::prelude::*;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

async fn head_of(addr: std::net::SocketAddr, path: &str) -> String {
    let mut stream = tokio::net::TcpStream::connect(addr).await.expect("connect");
    let request = format!("GET {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n");
    stream.write_all(request.as_bytes()).await.expect("request");
    let mut response = Vec::new();
    let _ = stream.read_to_end(&mut response).await;
    String::from_utf8_lossy(&response).to_ascii_lowercase()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_busy_rejection_tells_clients_when_to_retry() {
    let running = App::new()
        .runtime_config(RuntimeConfig::ephemeral().expect("runtime config"))
        .http_bind("127.0.0.1:0".parse().unwrap())
        .routes(|router| {
            router.get("/busy", || async {
                Err::<&'static str, _>(AppErr::from(Reject::Busy))
            });
            router.get("/gone", || async {
                Err::<&'static str, _>(AppErr::from(Reject::NoRoute))
            });
        })
        .start()
        .await
        .expect("start");
    let busy = head_of(running.http, "/busy").await;
    let gone = head_of(running.http, "/gone").await;
    running.shutdown().await.expect("shutdown");

    assert!(busy.starts_with("http/1.1 503"), "{busy:?}");
    assert!(busy.contains("retry-after: 1\r\n"), "{busy:?}");
    assert!(gone.starts_with("http/1.1 404"), "{gone:?}");
    assert!(!gone.contains("retry-after"), "{gone:?}");
}
