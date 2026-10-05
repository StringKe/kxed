use super::deadline::WriteDeadline;
use super::linger::LingeringClose;
use super::negotiate::{sniff_h2c, Protocol};
use crate::protocol::tls::TlsHandshake;
use crate::runtime::{H2Settings, HTTP_CONNECTION_BUFFER_BYTES};
use crate::{wait_for_watch, AxumRouter, HttpConnectionLimit, HttpConnectionPermit};
use axum::extract::ConnectInfo;
use axum::response::IntoResponse;
use axum::Extension;
use hyper_util::rt::{TokioIo, TokioTimer};
use hyper_util::service::TowerToHyperService;
use std::future::Future;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;
use tower_layer::Layer;

type Service =
    TowerToHyperService<axum::middleware::AddExtension<AxumRouter, ConnectInfo<SocketAddr>>>;

/// listener 级的协议选项：TLS 握手入口与 HTTP/2 设置；management 与独立 WebSocket 端口不开 HTTP/2。
#[derive(Clone, Default)]
pub(crate) struct ServeOptions {
    pub(crate) tls: Option<TlsHandshake>,
    pub(crate) h2: Option<H2Settings>,
}

/// 每条连接 task 共用的归属：连接与 h2 stream 归 `connections`，lingering close 归 `lingers`。
#[derive(Clone)]
pub(crate) struct ConnectionScope {
    pub(crate) connections: TaskTracker,
    pub(crate) lingers: TaskTracker,
    pub(crate) cancel: CancellationToken,
}

/// 返回的 JoinHandle 只拥有 accept 循环与 listener；每条连接由 `connections` tracker 拥有，
/// 因此停掉这个 task 不等于请求已经退出，停机必须另外 drain tracker。
/// 响应结束后的 lingering close 归 `lingers`：drain 等它但不把它计为被取消的连接。
pub(crate) fn serve(
    listener: TcpListener,
    router: AxumRouter,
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
    router: AxumRouter,
    mut shutdown: watch::Receiver<bool>,
    scope: ConnectionScope,
    limit: HttpConnectionLimit,
    options: Arc<ServeOptions>,
) -> std::io::Result<()> {
    let probe_router = probe_only(router.clone(), limit.busy_counter());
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
                let router = if permit.probe_only() {
                    probe_router.clone()
                } else {
                    router.clone()
                };
                let connection = Connection {
                    service: TowerToHyperService::new(Extension(ConnectInfo(peer)).layer(router)),
                    shutdown: shutdown.clone(),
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
fn probe_only(router: AxumRouter, busy: Arc<AtomicU64>) -> AxumRouter {
    router.layer(axum::middleware::from_fn(
        move |request: axum::extract::Request, next: axum::middleware::Next| {
            let busy = busy.clone();
            async move {
                if matches!(request.uri().path(), "/healthz" | "/readyz") {
                    return next.run(request).await;
                }
                busy.fetch_add(1, Ordering::Relaxed);
                crate::AppErr::new(axum::http::StatusCode::SERVICE_UNAVAILABLE, "").into_response()
            }
        },
    ))
}

/// ConnectInfo 每连接注入，handler 才能拿到真实对端地址；否则限流 key 只能退回客户端可伪造的 header。
struct Connection {
    service: Service,
    shutdown: watch::Receiver<bool>,
    scope: ConnectionScope,
    timeouts: (Duration, Duration),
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
            () = serve_tls(lingering, tls, h2, keep_alive, connection) => {}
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
    drive(stream, h2, keep_alive, connection).await;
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

async fn drive<IO>(io: IO, h2: Option<H2Settings>, keep_alive: bool, connection: Connection)
where
    IO: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let Connection {
        service,
        shutdown,
        scope,
        timeouts: (header_read_timeout, write_idle_timeout),
    } = connection;
    let io = WriteDeadline::new(io, write_idle_timeout);
    let upgraded = io.upgraded();
    if let Some(settings) = h2 {
        return drive_h2(TokioIo::new(io), service, &settings, shutdown, scope).await;
    }
    // with_upgrades 保留 WebSocket 的 HTTP/1 upgrade：升级成交后这个 future 立刻返回，
    // 之后的连接归 child task 所有，不会把 HTTP 连接 drain 拖到 deadline。
    // 没有 timer 时 hyper 的 header_read_timeout 不生效。
    let connection = hyper::server::conn::http1::Builder::new()
        .timer(TokioTimer::new())
        .header_read_timeout(header_read_timeout)
        .max_buf_size(HTTP_CONNECTION_BUFFER_BYTES)
        .keep_alive(keep_alive)
        .serve_connection(TokioIo::new(io), service)
        .with_upgrades();
    let idle = std::future::pending();
    run(
        connection,
        |connection| connection.graceful_shutdown(),
        shutdown,
        scope.cancel,
        idle,
        &upgraded,
    )
    .await;
}

#[cfg(feature = "http2")]
async fn drive_h2<IO>(
    io: TokioIo<WriteDeadline<IO>>,
    service: Service,
    settings: &H2Settings,
    shutdown: watch::Receiver<bool>,
    scope: ConnectionScope,
) where
    IO: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    use super::executor::{idle_expired, TrackedExecutor};
    let (executor, active) = TrackedExecutor::new(scope.connections.clone(), scope.cancel.clone());
    let connection =
        super::negotiate::http2_builder(executor, settings).serve_connection(io, service);
    let idle = idle_expired(active, settings.idle_timeout);
    let upgraded = AtomicBool::new(false);
    run(
        connection,
        |connection| connection.graceful_shutdown(),
        shutdown,
        scope.cancel,
        idle,
        &upgraded,
    )
    .await;
}

/// 配置层在缺 feature 时拒绝 `server.http.h2.enabled`，这里不会被调用。
#[cfg(not(feature = "http2"))]
async fn drive_h2<IO>(
    _io: TokioIo<WriteDeadline<IO>>,
    _service: Service,
    _settings: &H2Settings,
    _shutdown: watch::Receiver<bool>,
    _scope: ConnectionScope,
) {
    tracing::error!(
        category = "io",
        protocol = "http",
        "HTTP/2 connection reached a build without feature http2"
    );
}

/// 停机信号与 HTTP/2 空闲都只触发一次 graceful shutdown（HTTP/1 不再 keep-alive，HTTP/2 发 GOAWAY）。
async fn run<C>(
    connection: C,
    graceful: impl Fn(Pin<&mut C>),
    shutdown: watch::Receiver<bool>,
    cancel: CancellationToken,
    idle: impl Future<Output = ()>,
    upgraded: &AtomicBool,
) where
    C: Future<Output = Result<(), hyper::Error>>,
{
    tokio::pin!(connection);
    let signal = shutdown_signalled(shutdown);
    tokio::pin!(signal);
    tokio::pin!(idle);
    let mut closing = false;
    loop {
        tokio::select! {
            biased;
            // 取消即 return：连接 future 在同一个 await 点被 drop，socket、handler 与
            // streaming body 一起释放，在途请求的 permit 随之交回。
            () = cancel.cancelled() => return,
            result = connection.as_mut() => {
                // 连接 future 结束后 socket 只可能还被升级后的 WebSocket 持有。
                upgraded.store(true, Ordering::Release);
                if let Err(error) = result {
                    log_connection_error(&error);
                }
                return;
            }
            () = &mut signal, if !closing => {
                closing = true;
                graceful(connection.as_mut());
            }
            () = &mut idle, if !closing => {
                closing = true;
                graceful(connection.as_mut());
            }
        }
    }
}

async fn shutdown_signalled(mut shutdown: watch::Receiver<bool>) {
    wait_for_watch(&mut shutdown).await;
}

fn log_connection_error(error: &hyper::Error) {
    tracing::debug!(
        category = "io",
        status = "closed",
        handler = "connection",
        protocol = "http",
        lifecycle = "serve",
        error = %error,
        "HTTP connection ended with an error"
    );
}
