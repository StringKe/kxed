//! HTTP listener 的连接边界：请求头读取超时覆盖慢速请求头与空闲连接，连接上限在 request permit 之前生效。

use crate::protocol::http::serve as http_serve;
use crate::server::{HTTP_CONNECTION_BUFFER_BYTES, HTTP_HEADER_READ_TIMEOUT, HttpConnectionLimit};
use kxed_core::http::Router as AxumRouter;
use kxed_core::http::get;
use kxed_core::testing::EVENT_LIMIT;
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;

struct Served {
    addr: SocketAddr,
    busy: Arc<AtomicU64>,
    _shutdown: watch::Sender<bool>,
}

async fn serve_with(capacity: usize, header_read_timeout: Duration) -> Served {
    serve_limited(capacity, None, header_read_timeout).await
}

async fn serve_limited(
    capacity: usize,
    probe_reserve: Option<usize>,
    header_read_timeout: Duration,
) -> Served {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let busy = Arc::new(AtomicU64::new(0));
    let (shutdown, receiver) = watch::channel(false);
    let router = AxumRouter::new()
        .route("/", get(|| async { "ok" }))
        .route("/healthz", get(|| async { "ok" }));
    let limit = HttpConnectionLimit::new(capacity, busy.clone(), header_read_timeout);
    let limit = match probe_reserve {
        Some(reserve) => limit.with_probe_reserve(reserve),
        None => limit,
    };
    http_serve(
        listener,
        router,
        receiver,
        crate::protocol::http::ConnectionScope {
            connections: TaskTracker::new(),
            lingers: TaskTracker::new(),
            cancel: CancellationToken::new(),
        },
        limit,
        crate::protocol::http::ServeOptions::default(),
    );
    Served {
        addr,
        busy,
        _shutdown: shutdown,
    }
}

/// EOF 与连接错误都说明服务端已经关闭连接。
async fn wait_closed(stream: &mut TcpStream) {
    let mut buffer = [0_u8; 256];
    while let Ok(read) = stream.read(&mut buffer).await {
        if read == 0 {
            return;
        }
    }
}

const SHORT_HEADER_READ: Duration = Duration::from_millis(300);
/// 必须短于 HTTP_HEADER_READ_TIMEOUT（30s），否则被错误保留的连接会由请求头超时关闭，用例照样通过。
const BEFORE_HEADER_READ_TIMEOUT: Duration = Duration::from_secs(5);

async fn read_response(stream: &mut TcpStream) {
    let mut response = Vec::new();
    let mut buffer = [0_u8; 256];
    while !response.ends_with(b"\r\n\r\nok") {
        let read = stream.read(&mut buffer).await.unwrap();
        assert_ne!(read, 0, "the connection closed before the response");
        response.extend_from_slice(&buffer[..read]);
    }
}

#[tokio::test]
async fn idle_slow_header_and_keep_alive_connections_close_after_the_header_read_timeout() {
    let served = serve_with(8, SHORT_HEADER_READ).await;
    let connected = Instant::now();
    let mut idle = TcpStream::connect(served.addr).await.unwrap();
    let mut slow = TcpStream::connect(served.addr).await.unwrap();
    slow.write_all(b"GET / HTTP/1.1\r\nHost: kxed\r\n")
        .await
        .unwrap();
    let mut kept = TcpStream::connect(served.addr).await.unwrap();
    kept.write_all(b"GET / HTTP/1.1\r\nHost: kxed\r\n\r\n")
        .await
        .unwrap();
    read_response(&mut kept).await;

    let bound = Duration::from_secs(5);
    tokio::time::timeout(bound, wait_closed(&mut idle))
        .await
        .expect("an idle connection stayed open past the header read timeout");
    tokio::time::timeout(bound, wait_closed(&mut slow))
        .await
        .expect("a slow header stayed open past the header read timeout");
    tokio::time::timeout(bound, wait_closed(&mut kept))
        .await
        .expect("an idle keep-alive connection stayed open past the header read timeout");
    // 期限从 accept 起算，下界只能对连接建立前的时刻断言；读完 kept 的响应之后再取时刻会吃掉期限的一部分。
    assert!(connected.elapsed() >= SHORT_HEADER_READ);
}

/// 不带 `Connection: close`：只有服务端在一次响应后主动关闭，`read_to_end` 才会返回。
async fn one_request_until_close(addr: SocketAddr, path: &str) -> Vec<u8> {
    let mut stream = TcpStream::connect(addr).await.unwrap();
    let request = format!("GET {path} HTTP/1.1\r\nHost: kxed\r\n\r\n");
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut response = Vec::new();
    tokio::time::timeout(
        BEFORE_HEADER_READ_TIMEOUT,
        stream.read_to_end(&mut response),
    )
    .await
    .expect("a probe-reserve connection was kept alive")
    .unwrap();
    response
}

/// 请求行加请求头合计恰好 `total` 字节的 GET。
fn request_of(total: usize) -> Vec<u8> {
    let head = b"GET / HTTP/1.1\r\nHost: kxed\r\nConnection: close\r\nx-pad: \r\n\r\n";
    let mut request = head[..head.len() - 4].to_vec();
    request.resize(total - 4, b'a');
    request.extend_from_slice(b"\r\n\r\n");
    request
}

#[tokio::test]
async fn request_heads_up_to_the_connection_buffer_are_served_and_one_byte_more_is_rejected() {
    let served = serve_with(8, HTTP_HEADER_READ_TIMEOUT).await;
    for (total, status) in [
        (HTTP_CONNECTION_BUFFER_BYTES, &b"HTTP/1.1 200"[..]),
        (HTTP_CONNECTION_BUFFER_BYTES + 1, &b"HTTP/1.1 431"[..]),
    ] {
        let mut stream = TcpStream::connect(served.addr).await.unwrap();
        stream.write_all(&request_of(total)).await.unwrap();
        let mut response = Vec::new();
        tokio::time::timeout(EVENT_LIMIT, stream.read_to_end(&mut response))
            .await
            .expect("the connection stayed open after the response")
            .unwrap();
        assert!(response.starts_with(status), "{total}: {response:?}");
    }
}

#[tokio::test]
async fn a_full_listener_serves_only_probes_from_the_probe_reserve() {
    let served = serve_limited(1, Some(2), HTTP_HEADER_READ_TIMEOUT).await;
    let _business = TcpStream::connect(served.addr).await.unwrap();

    let probe = one_request_until_close(served.addr, "/healthz").await;
    assert!(probe.starts_with(b"HTTP/1.1 200"), "{probe:?}");
    assert_eq!(served.busy.load(Ordering::Relaxed), 0);
    let business = one_request_until_close(served.addr, "/").await;
    assert!(business.starts_with(b"HTTP/1.1 503"), "{business:?}");
    assert_eq!(served.busy.load(Ordering::Relaxed), 1);
}

#[tokio::test]
async fn a_full_listener_closes_new_connections_until_one_is_released() {
    let served = serve_with(2, HTTP_HEADER_READ_TIMEOUT).await;
    let first = TcpStream::connect(served.addr).await.unwrap();
    let _second = TcpStream::connect(served.addr).await.unwrap();
    let mut rejected = TcpStream::connect(served.addr).await.unwrap();
    tokio::time::timeout(BEFORE_HEADER_READ_TIMEOUT, wait_closed(&mut rejected))
        .await
        .expect("the connection over the limit was kept open");
    assert_eq!(served.busy.load(Ordering::Relaxed), 1);

    drop(first);
    // 服务端读到 EOF、连接 future 结束之后 permit 才归还。
    let deadline = Instant::now() + EVENT_LIMIT;
    loop {
        let mut stream = TcpStream::connect(served.addr).await.unwrap();
        stream
            .write_all(b"GET / HTTP/1.1\r\nHost: kxed\r\nConnection: close\r\n\r\n")
            .await
            .unwrap();
        let mut response = Vec::new();
        let _ = stream.read_to_end(&mut response).await;
        if response.starts_with(b"HTTP/1.1 200") {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "a released slot was never reused"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}
