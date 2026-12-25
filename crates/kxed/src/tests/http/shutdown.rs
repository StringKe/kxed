use super::*;

static PENDING_HANDLER_ENTERED: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);
static PENDING_HANDLER_DROPS: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);
static PENDING_BODY_ENTERED: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);
static PENDING_BODY_DROPS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// 停掉 server 主任务不代表 handler 与 body 已经退出，析构计数是唯一能证明它们真的被释放的观察量。
struct HttpDropProbe(&'static std::sync::atomic::AtomicUsize);

impl Drop for HttpDropProbe {
    fn drop(&mut self) {
        self.0.fetch_add(1, Ordering::Release);
    }
}

/// 吐一个 chunk 之后永久挂起的响应体：permit 挂在它身上，只有连接 future 被释放才会归还。
struct PendingChunks {
    first: Option<Bytes>,
    _probe: HttpDropProbe,
}

impl futures_util::Stream for PendingChunks {
    type Item = std::result::Result<Bytes, std::io::Error>;

    fn poll_next(
        self: std::pin::Pin<&mut Self>,
        _context: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Self::Item>> {
        match self.get_mut().first.take() {
            Some(chunk) => std::task::Poll::Ready(Some(Ok(chunk))),
            None => std::task::Poll::Pending,
        }
    }
}

pub(super) async fn http_shutdown_runtime() -> Arc<Runtime> {
    let mut config = InternalFabricConfig::with_ephemeral_ports().expect("config");
    config.capabilities = ProcessCapabilities::PUBLIC_CONNECTIONS;
    let runtime = boot_runtime(config, 1, Duration::from_secs(30), None)
        .await
        .expect("runtime");
    runtime.ready.store(true, Ordering::Release);
    runtime
}

pub(super) async fn serve_probe_http(runtime: &Arc<Runtime>, router: AxumRouter) -> SocketAddr {
    serve_http_as(
        runtime,
        router,
        crate::server::HttpListener::BusinessWithProbes,
    )
    .await
}

pub(super) async fn serve_http_as(
    runtime: &Arc<Runtime>,
    router: AxumRouter,
    kind: crate::server::HttpListener,
) -> SocketAddr {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind probe listener");
    let addr = listener.local_addr().expect("probe listener address");
    let router = track_http_requests(router, runtime.clone(), Default::default(), kind);
    runtime.tasks.lock().push(RuntimeTask::Http(http_serve(
        listener,
        router,
        runtime.shutdown_tx.subscribe(),
        crate::protocol::http::ConnectionScope {
            connections: runtime.http_connections.clone(),
            lingers: runtime.http_lingers.clone(),
            cancel: runtime.http_connection_cancel.clone(),
        },
        runtime.http_connection_limit(kind),
        crate::protocol::http::ServeOptions::default(),
    )));
    addr
}

async fn send_probe_get(addr: SocketAddr, path: &str) -> tokio::net::TcpStream {
    let mut stream = tokio::net::TcpStream::connect(addr)
        .await
        .expect("probe connect");
    let request = format!("GET {path} HTTP/1.1\r\nHost: {addr}\r\n\r\n");
    tokio::io::AsyncWriteExt::write_all(&mut stream, request.as_bytes())
        .await
        .expect("probe request");
    stream
}

pub(super) async fn read_until(client: &mut tokio::net::TcpStream, needle: &str) -> String {
    let mut buffer = Vec::new();
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        let mut chunk = [0_u8; 512];
        loop {
            let read = tokio::io::AsyncReadExt::read(client, &mut chunk)
                .await
                .expect("probe read");
            assert!(read > 0, "the connection closed before {needle} arrived");
            buffer.extend_from_slice(&chunk[..read]);
            let text = String::from_utf8_lossy(&buffer).into_owned();
            if text.contains(needle) {
                return text;
            }
        }
    })
    .await
    .expect("probe response bytes")
}

/// 被取消的连接可能还有已经写进内核缓冲的 chunk 尾巴，单次 read 命中它会误判成未关闭；
/// 只有读到 EOF 或错误才算 socket 真的释放。
async fn probe_socket_is_released(client: &mut tokio::net::TcpStream) -> bool {
    let released = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        let mut buffer = [0_u8; 512];
        loop {
            match tokio::io::AsyncReadExt::read(client, &mut buffer).await {
                Ok(0) | Err(_) => return,
                Ok(_) => {}
            }
        }
    })
    .await;
    released.is_ok()
}

async fn wait_for_counter(counter: &'static std::sync::atomic::AtomicUsize, target: usize) {
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        while counter.load(Ordering::Acquire) < target {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("probe counter reached the expected value");
}

async fn wait_for_metrics_line(runtime: &Arc<Runtime>, line: &str) {
    let found = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        while !runtime.render_metrics().contains(line) {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await;
    assert!(found.is_ok(), "metrics never contained {line}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_pending_http_handler_is_released_when_the_http_drain_slice_elapses() {
    let runtime = http_shutdown_runtime().await;
    let router = AxumRouter::new().route(
        "/pending",
        kxed_core::http::get(|| async {
            let _probe = HttpDropProbe(&PENDING_HANDLER_DROPS);
            PENDING_HANDLER_ENTERED.fetch_add(1, Ordering::Release);
            std::future::pending::<&'static str>().await
        }),
    );
    let addr = serve_probe_http(&runtime, router).await;
    let mut client = send_probe_get(addr, "/pending").await;
    wait_for_counter(&PENDING_HANDLER_ENTERED, 1).await;
    assert!(
        runtime
            .render_metrics()
            .contains("kxed_http_request_in_flight 1\n")
    );

    runtime.begin_shutdown();
    let window = Instant::now() + Duration::from_millis(300);
    runtime
        .stop_tasks(window, window, Instant::now() + Duration::from_secs(10))
        .await;

    assert_eq!(PENDING_HANDLER_DROPS.load(Ordering::Acquire), 1);
    let metrics = runtime.render_metrics();
    assert!(metrics.contains("kxed_http_request_in_flight 0\n"));
    assert!(metrics.contains("kxed_http_request_abandon_total{reason=\"shutdown_abort\"} 1\n"));
    assert!(
        probe_socket_is_released(&mut client).await,
        "the client socket must be closed once the HTTP drain slice elapses"
    );
    runtime
        .shutdown()
        .await
        .expect("a cleanly cancelled HTTP connection drain should not fail shutdown");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_stalled_streaming_body_is_released_when_the_http_drain_slice_elapses() {
    let runtime = http_shutdown_runtime().await;
    let router = AxumRouter::new().route(
        "/stream",
        kxed_core::http::get(|| async {
            PENDING_BODY_ENTERED.fetch_add(1, Ordering::Release);
            kxed_core::http::Body::from_stream(PendingChunks {
                first: Some(Bytes::from_static(b"first-chunk")),
                _probe: HttpDropProbe(&PENDING_BODY_DROPS),
            })
        }),
    );
    let addr = serve_probe_http(&runtime, router).await;
    let mut client = send_probe_get(addr, "/stream").await;
    wait_for_counter(&PENDING_BODY_ENTERED, 1).await;
    let response = read_until(&mut client, "first-chunk").await;
    assert!(response.starts_with("HTTP/1.1 200 OK"));
    assert!(
        runtime
            .render_metrics()
            .contains("kxed_http_request_in_flight 1\n")
    );

    runtime.begin_shutdown();
    let window = Instant::now() + Duration::from_millis(300);
    runtime
        .stop_tasks(window, window, Instant::now() + Duration::from_secs(10))
        .await;

    assert_eq!(PENDING_BODY_DROPS.load(Ordering::Acquire), 1);
    assert!(
        runtime
            .render_metrics()
            .contains("kxed_http_request_in_flight 0\n")
    );
    assert!(
        probe_socket_is_released(&mut client).await,
        "a stalled streaming body must not keep the socket open past the HTTP drain slice"
    );
    runtime
        .shutdown()
        .await
        .expect("a cleanly cancelled HTTP connection drain should not fail shutdown");
}

/// 服务端以 `Connection: close` 结束而对端仍开着时，收尾 task 继续持有 socket 最多 1s；
/// 它必须计入 HTTP drain，窗口到期后被取消，而不是在停机返回后仍占着 socket；响应已送达，不算停机错误。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_lingering_close_is_cancelled_by_the_http_drain() {
    let runtime = http_shutdown_runtime().await;
    let router = AxumRouter::new().route("/close", kxed_core::http::get(|| async { "closing" }));
    let addr = serve_probe_http(&runtime, router).await;
    let mut client = tokio::net::TcpStream::connect(addr).await.expect("connect");
    let request = format!("GET /close HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n");
    tokio::io::AsyncWriteExt::write_all(&mut client, request.as_bytes())
        .await
        .expect("request");
    let response = read_until(&mut client, "closing").await;
    assert!(response.starts_with("HTTP/1.1 200 OK"));
    assert!(
        probe_socket_is_released(&mut client).await,
        "server half-closes after the response"
    );
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        while runtime.http_lingers.is_empty() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("the closed connection lingers");

    let cancelled = crate::protocol::cancelled_lingers();
    runtime.begin_shutdown();
    runtime
        .stop_tasks(
            Instant::now(),
            Instant::now(),
            Instant::now() + Duration::from_secs(10),
        )
        .await;

    assert!(
        crate::protocol::cancelled_lingers() > cancelled,
        "cancellation must end the lingering read instead of waiting out its window"
    );
    assert!(runtime.http_connections.is_empty() && runtime.http_lingers.is_empty());
    runtime
        .shutdown()
        .await
        .expect("a delivered response is not a cancelled connection");
    drop(client);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn finished_responses_do_not_hold_the_shutdown_drain() {
    let runtime = http_shutdown_runtime().await;
    let router = AxumRouter::new().route("/done", kxed_core::http::get(|| async { "done" }));
    let addr = serve_probe_http(&runtime, router).await;
    let mut client = send_probe_get(addr, "/done").await;
    let response = read_until(&mut client, "done").await;
    assert!(response.starts_with("HTTP/1.1 200 OK"));
    wait_for_metrics_line(&runtime, "kxed_http_request_in_flight 0\n").await;

    runtime.begin_shutdown();
    let started = Instant::now();
    let deadline = Instant::now() + kxed_core::testing::UNTESTED_DEADLINE;
    runtime.stop_tasks(deadline, deadline, deadline).await;

    assert!(
        started.elapsed()
            < kxed_core::testing::geometric_midpoint(
                crate::protocol::LINGER_TIME,
                kxed_core::testing::UNTESTED_DEADLINE
            ),
        "an idle keep-alive connection must not hold the drain until the deadline"
    );
    runtime.shutdown().await.expect("shutdown");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn http_listener_stops_accepting_before_in_flight_request_drains() {
    let runtime = http_shutdown_runtime().await;
    let entered = Arc::new(tokio::sync::Notify::new());
    let release = Arc::new(tokio::sync::Notify::new());
    let (e, r) = (entered.clone(), release.clone());
    let router = AxumRouter::new().route(
        "/slow",
        kxed_core::http::get(move || {
            let (e, r) = (e.clone(), r.clone());
            async move {
                e.notify_one();
                r.notified().await;
                "settled"
            }
        }),
    );
    let addr = serve_probe_http(&runtime, router).await;
    let mut client = send_probe_get(addr, "/slow").await;
    entered.notified().await;

    runtime.begin_shutdown();
    let deadline = Instant::now() + kxed_core::testing::EVENT_LIMIT;
    runtime.stop_http_accept_loops(deadline).await;
    assert!(
        tokio::net::TcpStream::connect(addr).await.is_err(),
        "listener must stop accepting new connections before in-flight requests drain"
    );

    release.notify_one();
    let response = read_until(&mut client, "settled").await;
    assert!(response.starts_with("HTTP/1.1 200 OK"), "{response}");
    runtime.stop_tasks(deadline, deadline, deadline).await;
    runtime.shutdown().await.expect("shutdown");
}
