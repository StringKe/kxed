//! graceful 窗口内已接纳的 HTTP 响应必须写完，客户端提前断开的流式响应必须立刻交回
//! 在途预算，WebSocket handler 必须随停机释放。三者共用同一批连接 owner。

use futures_util::StreamExt;
use kxed::prelude::*;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

static SLOW_HANDLER_ENTERED: AtomicUsize = AtomicUsize::new(0);
static SLOWER_HANDLER_ENTERED: AtomicUsize = AtomicUsize::new(0);
static WS_HANDLER_ENTERED: AtomicUsize = AtomicUsize::new(0);
static WS_HANDLER_DROPS: AtomicUsize = AtomicUsize::new(0);
static ENDLESS_CHUNK: [u8; 64 * 1024] = [b'x'; 64 * 1024];

struct WsHandlerProbe;

impl Drop for WsHandlerProbe {
    fn drop(&mut self) {
        WS_HANDLER_DROPS.fetch_add(1, Ordering::Release);
    }
}

/// 客户端断开只有在 server 真的尝试写才会暴露成 EPIPE/ECONNRESET；chunk 要足够大、
/// 间隔要足够短，socket 缓冲才会在几十毫秒内写满并把错误交回 body。
fn endless_body() -> kxed::axum::body::Body {
    let stream = futures_util::stream::unfold(0_usize, |sent| async move {
        tokio::time::sleep(Duration::from_millis(1)).await;
        let chunk = Bytes::from_static(&ENDLESS_CHUNK);
        Some((Ok::<Bytes, std::io::Error>(chunk), sent + 1))
    });
    kxed::axum::body::Body::from_stream(stream)
}

async fn open_get(addr: SocketAddr, path: &str) -> tokio::net::TcpStream {
    let mut stream = tokio::net::TcpStream::connect(addr).await.expect("connect");
    let request = format!("GET {path} HTTP/1.1\r\nHost: {addr}\r\n\r\n");
    stream
        .write_all(request.as_bytes())
        .await
        .expect("HTTP request");
    stream
}

async fn read_until(client: &mut tokio::net::TcpStream, needle: &str) -> String {
    let mut buffer = Vec::new();
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        let mut chunk = [0_u8; 1024];
        loop {
            let read = client.read(&mut chunk).await.expect("HTTP read");
            assert!(read > 0, "the connection closed before {needle} arrived");
            buffer.extend_from_slice(&chunk[..read]);
            let text = String::from_utf8_lossy(&buffer).into_owned();
            if text.contains(needle) {
                return text;
            }
        }
    })
    .await
    .expect("HTTP response bytes")
}

async fn scrape(addr: SocketAddr) -> String {
    let mut stream = tokio::net::TcpStream::connect(addr).await.expect("connect");
    let request = format!("GET /metrics HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n");
    stream
        .write_all(request.as_bytes())
        .await
        .expect("metrics request");
    let mut response = String::new();
    stream
        .read_to_string(&mut response)
        .await
        .expect("metrics response");
    response
}

fn metric_value(text: &str, name: &str) -> u64 {
    text.lines()
        .find_map(|line| {
            line.strip_prefix(name)
                .and_then(|rest| rest.trim().parse().ok())
        })
        .unwrap_or_else(|| panic!("metrics did not contain {name}"))
}

async fn wait_for_in_flight(addr: SocketAddr, expected: u64) {
    let observed = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        loop {
            let metrics = scrape(addr).await;
            let value = metric_value(&metrics, "kxed_http_requests_in_flight");
            if value == expected {
                return value;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    assert_eq!(
        observed.ok(),
        Some(expected),
        "kxed_http_requests_in_flight never reached {expected}"
    );
}

async fn wait_for_counter(counter: &'static AtomicUsize, target: usize) {
    let reached = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        while counter.load(Ordering::Acquire) < target {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await;
    assert!(reached.is_ok(), "the probe counter never reached {target}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_response_accepted_before_shutdown_is_completed() {
    let running = App::new()
        .runtime_config(RuntimeConfig::ephemeral().expect("runtime config"))
        .http_bind("127.0.0.1:0".parse().unwrap())
        .routes(|router| {
            router.get("/slow", || async {
                SLOW_HANDLER_ENTERED.fetch_add(1, Ordering::Release);
                tokio::time::sleep(Duration::from_millis(200)).await;
                "done"
            });
        })
        .start()
        .await
        .expect("start");

    let mut client = open_get(running.http, "/slow").await;
    wait_for_counter(&SLOW_HANDLER_ENTERED, 1).await;
    let shutdown = tokio::spawn(async move { running.shutdown().await });

    let response = read_until(&mut client, "done").await;
    assert!(
        response.starts_with("HTTP/1.1 200 OK"),
        "unexpected response: {response}"
    );
    shutdown.await.expect("shutdown task").expect("shutdown");
}

/// 默认 assembly 的 begin_drain 单体上限约是 12s 窗口的 25% 再按 7 个 plugin 均分（约 430ms），
/// 比它长、但短于 Transport HTTP drain 切片（1.2s）的在途请求，停机不能因此报错。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_response_longer_than_the_begin_drain_share_does_not_fail_shutdown() {
    let running = App::new()
        .runtime_config(RuntimeConfig::ephemeral().expect("runtime config"))
        .http_bind("127.0.0.1:0".parse().unwrap())
        .routes(|router| {
            router.get("/slower", || async {
                SLOWER_HANDLER_ENTERED.fetch_add(1, Ordering::Release);
                tokio::time::sleep(Duration::from_millis(700)).await;
                "done"
            });
        })
        .start()
        .await
        .expect("start");

    let mut client = open_get(running.http, "/slower").await;
    wait_for_counter(&SLOWER_HANDLER_ENTERED, 1).await;
    let shutdown = tokio::spawn(async move { running.shutdown().await });

    let response = read_until(&mut client, "done").await;
    assert!(
        response.starts_with("HTTP/1.1 200 OK"),
        "unexpected response: {response}"
    );
    shutdown.await.expect("shutdown task").expect("shutdown");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_client_that_disconnects_mid_stream_returns_the_in_flight_budget() {
    let running = App::new()
        .runtime_config(RuntimeConfig::ephemeral().expect("runtime config"))
        .http_bind("127.0.0.1:0".parse().unwrap())
        .routes(|router| {
            router.get("/endless", || async { endless_body() });
        })
        .start()
        .await
        .expect("start");
    let addr = running.http;

    let mut client = open_get(addr, "/endless").await;
    read_until(&mut client, "HTTP/1.1 200 OK").await;
    wait_for_in_flight(addr, 1).await;

    drop(client);
    wait_for_in_flight(addr, 0).await;

    running.shutdown().await.expect("shutdown");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn shutdown_releases_websocket_handlers_and_closes_the_socket() {
    let running = App::new()
        .runtime_config(RuntimeConfig::ephemeral().expect("runtime config"))
        .http_bind("127.0.0.1:0".parse().unwrap())
        .routes(|router| {
            router.ws("/socket", |mut socket: Ws| async move {
                let _probe = WsHandlerProbe;
                WS_HANDLER_ENTERED.fetch_add(1, Ordering::Release);
                while socket.recv().await?.is_some() {}
                Ok(())
            });
        })
        .start()
        .await
        .expect("start");

    let (mut socket, _) = tokio_tungstenite::connect_async(format!("ws://{}/socket", running.http))
        .await
        .expect("WebSocket connect");
    wait_for_counter(&WS_HANDLER_ENTERED, 1).await;

    running.shutdown().await.expect("shutdown");

    assert_eq!(
        WS_HANDLER_DROPS.load(Ordering::Acquire),
        1,
        "the WebSocket handler must be dropped once shutdown returns"
    );
    let closed = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, socket.next())
        .await
        .expect("the WebSocket client observes the close");
    assert!(
        matches!(
            &closed,
            None | Some(Err(_)) | Some(Ok(tokio_tungstenite::tungstenite::Message::Close(_)))
        ),
        "unexpected frame after shutdown: {closed:?}"
    );
}

/// 自有 accept 循环替代 `axum::serve` 之后，对端地址靠显式注入的 `ConnectInfo` 供给；
/// 少了这一层编译照样通过，依赖它做限流 key 的 plugin 会静默退回可伪造的 header。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_handler_observes_the_real_peer_address() {
    use kxed::axum::extract::ConnectInfo;

    let running = App::new()
        .runtime_config(RuntimeConfig::ephemeral().expect("runtime config"))
        .http_bind("127.0.0.1:0".parse().unwrap())
        .routes(|router| {
            router.get(
                "/peer",
                |ConnectInfo(peer): ConnectInfo<SocketAddr>| async move { peer.to_string() },
            );
        })
        .start()
        .await
        .expect("start");

    let mut client = tokio::net::TcpStream::connect(running.http)
        .await
        .expect("connect");
    let local = client.local_addr().expect("client local addr");
    let request = format!(
        "GET /peer HTTP/1.1\r\nHost: {}\r\nConnection: close\r\n\r\n",
        running.http
    );
    client
        .write_all(request.as_bytes())
        .await
        .expect("HTTP request");
    let mut response = String::new();
    client
        .read_to_string(&mut response)
        .await
        .expect("HTTP response");
    running.shutdown().await.expect("shutdown");

    assert!(
        response.starts_with("HTTP/1.1 200 OK"),
        "unexpected response: {response}"
    );
    assert!(
        response.ends_with(&local.to_string()),
        "handler saw {response:?}, client bound {local}"
    );
}
