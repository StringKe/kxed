//! HTTP/2：TLS 下按 ALPN 协商、明文 prior knowledge h2c，请求层上限与 drain 在 h2 stream 上照样生效。

use super::tls_support::{https_client, identity, runtime, CertFiles};
use futures_util::{SinkExt, StreamExt};
use kxed::prelude::*;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

fn plaintext_runtime(overrides: &[(&str, &str)]) -> RuntimeConfig {
    let mut loader = ConfigLoader::testing();
    for (path, value) in [
        ("fabric.cluster.bind", "127.0.0.1:0"),
        ("fabric.gossip.bind", "127.0.0.1:0"),
        ("server.http.bind", "127.0.0.1:0"),
        ("server.tcp.bind", "127.0.0.1:0"),
        ("server.udp.bind", "127.0.0.1:0"),
        ("tasks.storage.url", "sqlite::memory:"),
        ("server.http.h2.enabled", "true"),
        ("server.http.h2.h2c", "true"),
    ]
    .iter()
    .chain(overrides)
    {
        loader = loader.with_override(path, *value).expect("override");
    }
    RuntimeConfig::from_repository(loader.load().expect("load")).expect("runtime config")
}

fn routes(router: &mut Router) {
    router.get("/hello", || async { "world" });
    router.post("/echo", |body: Bytes| async move { body });
}

#[tokio::test]
async fn tls_clients_that_offer_h2_get_http2() {
    let id = identity();
    let files = CertFiles::new(&id);
    let running = App::new()
        .runtime_config(runtime(&files, &[("server.http.h2.enabled", "true")]))
        .routes(routes)
        .start()
        .await
        .expect("start");
    let url = format!("https://localhost:{}/hello", running.http_addr().port());
    let h2 = https_client(&[&id], &[b"h2", b"http/1.1"])
        .get(&url)
        .send()
        .await
        .expect("h2 request");
    let h1 = https_client(&[&id], &[b"http/1.1"])
        .get(&url)
        .send()
        .await
        .expect("h1 request");
    running.shutdown().await.expect("shutdown");
    assert_eq!(h2.version(), reqwest::Version::HTTP_2);
    assert_eq!(h1.version(), reqwest::Version::HTTP_11);
}

#[tokio::test]
async fn plaintext_prior_knowledge_gets_h2c_and_http1_still_works() {
    let running = App::new()
        .runtime_config(plaintext_runtime(&[]))
        .routes(routes)
        .start()
        .await
        .expect("start");
    let url = format!("http://{}/hello", running.http_addr());
    let h2 = reqwest::Client::builder()
        .http2_prior_knowledge()
        .build()
        .unwrap()
        .get(&url)
        .send()
        .await
        .expect("h2c");
    let h1 = reqwest::Client::builder()
        .http1_only()
        .build()
        .unwrap()
        .get(&url)
        .send()
        .await
        .expect("h1");
    let (h2_version, h1_version) = (h2.version(), h1.version());
    let body = h2.text().await.expect("body");
    running.shutdown().await.expect("shutdown");
    assert_eq!(h2_version, reqwest::Version::HTTP_2);
    assert_eq!(h1_version, reqwest::Version::HTTP_11);
    assert_eq!(body, "world");
}

#[tokio::test]
async fn an_h2_body_over_the_limit_is_rejected_with_413() {
    let running = App::new()
        .runtime_config(plaintext_runtime(&[("server.http.max_body_bytes", "1024")]))
        .routes(routes)
        .start()
        .await
        .expect("start");
    let client = reqwest::Client::builder()
        .http2_prior_knowledge()
        .build()
        .unwrap();
    let url = format!("http://{}/echo", running.http_addr());
    let small = client
        .post(&url)
        .body(vec![b'a'; 512])
        .send()
        .await
        .expect("small body");
    let large = client
        .post(&url)
        .body(vec![b'a'; 4096])
        .send()
        .await
        .expect("large body");
    let (small_status, large_status) = (small.status(), large.status());
    running.shutdown().await.expect("shutdown");
    assert_eq!(small_status, 200);
    assert_eq!(large_status, 413);
}

/// h2 stream 由 executor 另行 spawn：drain 截止时它也必须被取消，handler future 随之 drop。
#[tokio::test]
async fn drain_cancels_in_flight_h2_streams() {
    let dropped = Arc::new(AtomicBool::new(false));
    let marker = dropped.clone();
    let started = Arc::new(tokio::sync::Notify::new());
    let entered = started.clone();
    let running = App::new()
        .runtime_config(plaintext_runtime(&[]))
        .routes(move |router| {
            let marker = marker.clone();
            let entered = entered.clone();
            router.get("/stuck", move || {
                let guard = DropFlag(marker.clone());
                let entered = entered.clone();
                async move {
                    let _guard = guard;
                    entered.notify_one();
                    std::future::pending::<()>().await;
                    "never"
                }
            });
        })
        .start()
        .await
        .expect("start");
    let client = reqwest::Client::builder()
        .http2_prior_knowledge()
        .build()
        .unwrap();
    let url = format!("http://{}/stuck", running.http_addr());
    let request = tokio::spawn(async move { client.get(url).send().await });
    started.notified().await;
    let shutdown = tokio::time::timeout(Duration::from_secs(30), running.shutdown())
        .await
        .expect("shutdown must not wait for a stuck h2 stream forever");
    request.abort();
    // 与 HTTP/1 卡住的 handler 一样：drain 切片到期后取消连接，并把取消数报告为停机错误。
    let error = shutdown
        .expect_err("a cancelled stream is reported")
        .to_string();
    assert!(
        error.contains("HTTP connection drain slice elapsed"),
        "{error}"
    );
    assert!(
        dropped.load(Ordering::SeqCst),
        "the h2 handler future must be dropped by drain"
    );
}

struct DropFlag(Arc<AtomicBool>);

impl Drop for DropFlag {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

#[tokio::test]
async fn websocket_stays_on_http1_when_h2c_is_enabled() {
    let running = App::new()
        .runtime_config(plaintext_runtime(&[]))
        .ws("/echo", |mut socket: Ws, _ctx: ConnCtx| async move {
            while let Some(frame) = socket.recv().await? {
                if let WsFrame::Text(text) = frame {
                    socket.send_text(text)?;
                }
            }
            Ok(())
        })
        .start()
        .await
        .expect("start");
    let url = format!("ws://{}/echo", running.http_addr());
    let (mut socket, _) = tokio_tungstenite::connect_async(url)
        .await
        .expect("WebSocket handshake");
    socket
        .send(tokio_tungstenite::tungstenite::Message::text("ping"))
        .await
        .expect("send");
    let echoed = tokio::time::timeout(Duration::from_secs(5), socket.next())
        .await
        .expect("echo in time");
    drop(socket);
    running.shutdown().await.expect("shutdown");
    assert_eq!(
        echoed
            .expect("frame")
            .expect("frame ok")
            .into_text()
            .expect("text")
            .as_str(),
        "ping"
    );
}
