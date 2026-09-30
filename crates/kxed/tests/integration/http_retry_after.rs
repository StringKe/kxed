//! 503 带 `Retry-After: 1`：覆盖 handler 返回 `Reject::Busy` 与 `server.http.max_in_flight` 名额耗尽时框架准入层的拒绝；非 503 不带。

use kxed::prelude::*;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::Notify;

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

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_exhausted_request_slot_rejection_tells_clients_when_to_retry() {
    let repository = ConfigLoader::testing()
        .with_override("fabric.cluster.bind", "127.0.0.1:0")
        .and_then(|loader| loader.with_override("fabric.gossip.bind", "127.0.0.1:0"))
        .and_then(|loader| loader.with_override("server.tcp.bind", "127.0.0.1:0"))
        .and_then(|loader| loader.with_override("server.udp.bind", "127.0.0.1:0"))
        .and_then(|loader| loader.with_override("tasks.storage.url", "sqlite::memory:"))
        .and_then(|loader| loader.with_override("server.http.max_in_flight", 1))
        .and_then(|loader| loader.load())
        .expect("config repository");
    let entered = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let (handler_entered, handler_release) = (entered.clone(), release.clone());
    let running = App::new()
        .runtime_config(RuntimeConfig::from_repository(repository).expect("runtime config"))
        .http_bind("127.0.0.1:0".parse().unwrap())
        .routes(move |router| {
            router.get("/hold", move || {
                let (entered, release) = (handler_entered.clone(), handler_release.clone());
                async move {
                    entered.notify_one();
                    release.notified().await;
                    "released"
                }
            });
            router.get("/alive", || async { "alive" });
        })
        .start()
        .await
        .expect("start");
    let holder = tokio::spawn(head_of(running.http, "/hold"));
    tokio::time::timeout(Duration::from_secs(5), entered.notified())
        .await
        .expect("the holding request took the only request slot");

    let rejected = head_of(running.http, "/alive").await;
    release.notify_one();
    let held = holder.await.expect("holder");
    let alive = head_of(running.http, "/alive").await;
    running.shutdown().await.expect("shutdown");

    assert!(rejected.starts_with("http/1.1 503"), "{rejected:?}");
    assert!(rejected.contains("retry-after: 1\r\n"), "{rejected:?}");
    assert!(!rejected.contains("x-request-id"), "{rejected:?}");
    assert!(held.starts_with("http/1.1 200"), "{held:?}");
    assert!(alive.starts_with("http/1.1 200"), "{alive:?}");
}
