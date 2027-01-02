use super::drive::{Connection, HyperService, drive};
use super::linger::LingeringClose;
use super::negotiate::{Protocol, sniff_h2c};
use super::trailing_slash::{TrailingSlashLayer, TrailingSlashPolicy};
use crate::protocol::tls::TlsHandshake;
use crate::server::{H2Settings, HttpConnectionLimit, HttpConnectionPermit, wait_for_watch};
use kxed_core::http::middleware::{BoxHttpService, Middleware, Next, from_fn};
use kxed_core::http::response::IntoResponse;
use kxed_core::http::uri::Scheme;
use kxed_core::http::{Request, Router, StatusCode};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;

const SERVE_ACCEPT_ERROR_BACKOFF: Duration = Duration::from_millis(100);

/// listener 级的协议选项：TLS 握手入口与 HTTP/2 设置；management 与独立 WebSocket 端口不开 HTTP/2。
#[derive(Clone, Default)]
pub(crate) struct ServeOptions {
    pub(crate) tls: Option<TlsHandshake>,
    pub(crate) h2: Option<H2Settings>,
    /// 取消时已建连接开始收口，早于整体停机信号。
    pub(crate) goaway: Option<CancellationToken>,
    /// 最终 HTTP `Service` 外层的尾斜杠归一化策略（显式放行探针端点）。
    pub(crate) trailing_slash: TrailingSlashPolicy,
}

/// 每条连接 task 共用的归属：连接与 h2 stream 归 `connections`，lingering close 归 `lingers`。
#[derive(Clone)]
pub(crate) struct ConnectionScope {
    pub(crate) connections: TaskTracker,
    pub(crate) lingers: TaskTracker,
    pub(crate) cancel: CancellationToken,
}

fn is_connection_accept_error(error: &std::io::Error) -> bool {
    matches!(
        error.kind(),
        std::io::ErrorKind::ConnectionRefused
            | std::io::ErrorKind::ConnectionAborted
            | std::io::ErrorKind::ConnectionReset
            | std::io::ErrorKind::Interrupted
    )
}

trait AcceptConnection {
    fn accept(
        &mut self,
    ) -> impl std::future::Future<Output = std::io::Result<(TcpStream, std::net::SocketAddr)>> + Send;
}

impl AcceptConnection for TcpListener {
    fn accept(
        &mut self,
    ) -> impl std::future::Future<Output = std::io::Result<(TcpStream, std::net::SocketAddr)>> + Send
    {
        TcpListener::accept(self)
    }
}

/// 零配置直接启动 HTTP/1 服务（供测试 mock server 与轻量场景使用）。
/// 对齐 axum：`accept()` 遇到连接级错误立即继续，其余所有错误均记录并短暂退避重试，不退出整个服务。
pub async fn serve_router(listener: TcpListener, router: Router) -> std::io::Result<()> {
    serve_with_acceptor(listener, router, SERVE_ACCEPT_ERROR_BACKOFF).await
}

async fn serve_with_acceptor<A: AcceptConnection + Send>(
    mut acceptor: A,
    router: Router,
    backoff: Duration,
) -> std::io::Result<()> {
    let service = router.into_service();
    loop {
        let (stream, peer) = match acceptor.accept().await {
            Ok(accepted) => accepted,
            Err(error) if is_connection_accept_error(&error) => continue,
            Err(error) => {
                tracing::warn!(
                    category = "io",
                    status = "retrying",
                    protocol = "http",
                    error = %error,
                    "serve accept failed; retrying after backoff"
                );
                tokio::time::sleep(backoff).await;
                continue;
            }
        };
        let hyper_svc = HyperService::new(service.clone(), peer);
        tokio::spawn(async move {
            let io = hyper_util::rt::TokioIo::new(stream);
            let _ = hyper::server::conn::http1::Builder::new()
                .timer(hyper_util::rt::TokioTimer::new())
                .max_headers(100)
                .serve_connection(io, hyper_svc)
                .with_upgrades()
                .await;
        });
    }
}

/// 返回的 JoinHandle 只拥有 accept 循环与 listener；每条连接由 `connections` tracker 拥有，因此停掉这个 task 不等于请求已经退出，停机必须另外 drain tracker。
/// 响应结束后的 lingering close 归 `lingers`：drain 等它但不把它计为被取消的连接。
pub(crate) fn serve(
    listener: TcpListener,
    router: Router,
    shutdown: watch::Receiver<bool>,
    scope: ConnectionScope,
    limit: HttpConnectionLimit,
    options: ServeOptions,
) -> tokio::task::JoinHandle<std::io::Result<()>> {
    tokio::spawn(accept_loop(
        listener,
        router,
        shutdown,
        scope,
        limit,
        Arc::new(options),
    ))
}

async fn accept_loop(
    listener: TcpListener,
    router: Router,
    mut shutdown: watch::Receiver<bool>,
    scope: ConnectionScope,
    limit: HttpConnectionLimit,
    options: Arc<ServeOptions>,
) -> std::io::Result<()> {
    let mut base_service = router.into_service();
    // 进程内终止 TLS 的 listener 给每个请求写 `Scheme::HTTPS`，SecurityPlugin 的 HTTPS 跳转据此放行。
    if options.tls.is_some() {
        let inner = base_service;
        base_service = BoxHttpService::from_fn(move |mut req: Request| {
            let inner = inner.clone();
            async move {
                req.extensions_mut().insert(Scheme::HTTPS);
                inner.call(req).await
            }
        });
    }
    let trailing = TrailingSlashLayer::new(options.trailing_slash);
    let normal_service = trailing.wrap(base_service.clone());
    let probe_service = trailing.wrap(probe_only(base_service, limit.busy_counter()));

    // 连接只等这一个收口 token：drain 的 goaway 是它的父 token；本循环只在停机时退出，退出或被 abort 时 guard 取消它。
    let closing = options
        .goaway
        .as_ref()
        .map_or_else(CancellationToken::new, CancellationToken::child_token);
    let _closing_on_exit = closing.clone().drop_guard();
    loop {
        let accepted = tokio::select! {
            biased;
            () = wait_for_watch(&mut shutdown) => break,
            accepted = listener.accept() => accepted,
        };
        match accepted {
            Ok((stream, peer)) => {
                // 满载时立即关闭而不是停止 accept：客户端与负载均衡器马上看到失败并换后端，不在 backlog 里等到超时。
                let Some(permit) = limit.try_admit() else {
                    drop(stream);
                    continue;
                };
                crate::protocol::accept::enable_liveness_bounds(&stream, "http");
                let svc = if permit.probe_only() {
                    probe_service.clone()
                } else {
                    normal_service.clone()
                };
                let connection = Connection {
                    service: HyperService::new(svc, peer),
                    closing: closing.clone(),
                    scope: scope.clone(),
                    timeouts: (limit.header_read_timeout(), limit.write_idle_timeout()),
                };
                scope.connections.spawn(serve_connection(
                    stream,
                    connection,
                    permit,
                    options.clone(),
                ));
            }
            Err(error) => {
                if !crate::protocol::accept::retry_after(&error, "http", &mut shutdown).await {
                    break;
                }
            }
        }
    }
    // 循环退出即 drop listener，端口在停机的第一段就释放；已建连接继续由 tracker 拥有到 drain。
    drop(listener);
    Ok(())
}

/// 探针预留名额上的连接不能被业务请求借用来绕过连接上限，`/metrics` 的慢读 body 也不能占住它。
fn probe_only(inner: BoxHttpService, busy: Arc<AtomicU64>) -> BoxHttpService {
    from_fn(move |request: Request, next: Next| {
        let busy = busy.clone();
        async move {
            if matches!(request.uri().path(), "/healthz" | "/readyz") {
                return next.run(request).await;
            }
            busy.fetch_add(1, Ordering::Relaxed);
            crate::AppErr::new(StatusCode::SERVICE_UNAVAILABLE, "").into_response()
        }
    })
    .wrap(inner)
}

/// 连接 permit 由这个 future 持有，握手、协议探测与服务结束时随之交回。
async fn serve_connection(
    stream: TcpStream,
    connection: Connection,
    permit: HttpConnectionPermit,
    options: Arc<ServeOptions>,
) {
    // 探针预留连接只服务 HTTP/1 的 /healthz 与 /readyz，不给它多路复用的 stream。
    let h2 = options.h2.filter(|_| !permit.probe_only());
    let keep_alive = !permit.probe_only();
    let cancel = connection.scope.cancel.clone();
    if let Some(tls) = &options.tls {
        let lingering =
            LingeringClose::new(stream, connection.scope.lingers.clone(), cancel.clone());
        tokio::select! {
            biased;
            () = cancel.cancelled() => {}
            () = Box::pin(serve_tls(lingering, tls, h2, keep_alive, connection)) => {}
        }
        return;
    }
    let protocol = match h2 {
        Some(settings) if settings.h2c => {
            let sniffed = tokio::select! {
                biased;
                () = cancel.cancelled() => None,
                sniffed = sniff_h2c(&stream, connection.timeouts.0) => sniffed,
            };
            let Some(protocol) = sniffed else {
                return;
            };
            protocol
        }
        _ => Protocol::Http1,
    };
    let io = LingeringClose::new(stream, connection.scope.lingers.clone(), cancel);
    let h2 = h2.filter(|_| protocol == Protocol::Http2);
    drive(io, h2, keep_alive, connection).await;
}

#[cfg(any(feature = "tls", feature = "tls-ring"))]
async fn serve_tls(
    io: LingeringClose,
    tls: &TlsHandshake,
    h2: Option<H2Settings>,
    keep_alive: bool,
    connection: Connection,
) {
    let Some(stream) = tls.accept(io, tls.timeout()).await else {
        return;
    };
    let h2 = h2.filter(|_| crate::protocol::tls::negotiated_h2(&stream));
    Box::pin(drive(stream, h2, keep_alive, connection)).await;
}

#[cfg(not(any(feature = "tls", feature = "tls-ring")))]
async fn serve_tls(
    _io: LingeringClose,
    tls: &TlsHandshake,
    _h2: Option<H2Settings>,
    _keep_alive: bool,
    _connection: Connection,
) {
    match *tls {}
}

#[cfg(test)]
mod tests {
    use super::*;
    use kxed_core::http::get;
    use std::collections::VecDeque;
    use std::sync::atomic::AtomicUsize;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    struct FaultInjectingListener {
        errors: VecDeque<std::io::Error>,
        injected_count: Arc<AtomicUsize>,
        inner: TcpListener,
    }

    impl AcceptConnection for FaultInjectingListener {
        async fn accept(&mut self) -> std::io::Result<(TcpStream, std::net::SocketAddr)> {
            if let Some(error) = self.errors.pop_front() {
                self.injected_count.fetch_add(1, Ordering::SeqCst);
                return Err(error);
            }
            self.inner.accept().await
        }
    }

    #[tokio::test]
    async fn serve_router_retries_transient_and_unknown_accept_errors_in_real_loop() {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("local_addr");
        let injected_count = Arc::new(AtomicUsize::new(0));
        let faulty = FaultInjectingListener {
            errors: VecDeque::from([
                std::io::Error::from(std::io::ErrorKind::ConnectionAborted),
                std::io::Error::from(std::io::ErrorKind::OutOfMemory),
                std::io::Error::new(std::io::ErrorKind::InvalidInput, "unlisted accept error"),
                std::io::Error::other("unknown listener error"),
            ]),
            injected_count: Arc::clone(&injected_count),
            inner: listener,
        };
        let router = Router::new().route("/ping", get(|| async { "pong" }));
        let server = tokio::spawn(serve_with_acceptor(
            faulty,
            router,
            Duration::from_millis(5),
        ));

        let mut stream = TcpStream::connect(addr).await.expect("connect");
        stream
            .write_all(b"GET /ping HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
            .await
            .expect("write");
        let mut response = Vec::new();
        tokio::time::timeout(Duration::from_secs(2), stream.read_to_end(&mut response))
            .await
            .expect("response in time")
            .expect("read");
        let text = String::from_utf8_lossy(&response);
        assert!(text.starts_with("HTTP/1.1 200 OK"), "{text}");
        assert!(text.ends_with("pong"), "{text}");
        assert_eq!(injected_count.load(Ordering::SeqCst), 4);
        assert!(!server.is_finished(), "accept loop must stay alive");
        server.abort();
    }
}
