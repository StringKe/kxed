use super::server::ConnectionScope;
use super::signals::{Signal, Signals};
use super::trailing_slash::TrailingSlashService;
use super::write_deadline::WriteDeadline;
use crate::runtime::{H2Settings, HTTP_CONNECTION_BUFFER_BYTES};
use axum::extract::ConnectInfo;
use axum::Router as AxumRouter;
use hyper_util::rt::{TokioIo, TokioTimer};
use hyper_util::service::TowerToHyperService;
use std::future::Future;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio_util::sync::CancellationToken;

pub(super) type Service = TowerToHyperService<
    TrailingSlashService<axum::middleware::AddExtension<AxumRouter, ConnectInfo<SocketAddr>>>,
>;

/// ConnectInfo 每连接注入，handler 才能拿到真实对端地址；否则限流 key 只能退回客户端可伪造的 header。
pub(super) struct Connection {
    pub(super) service: Service,
    /// 整体停机或 drain 开始（goaway）时由 listener 取消，连接据此收口。
    pub(super) closing: CancellationToken,
    pub(super) scope: ConnectionScope,
    /// `(header_read_timeout, write_idle_timeout)`
    pub(super) timeouts: (Duration, Duration),
}

/// 协议已经确定（明文前言或 TLS ALPN）之后在连接 IO 上运行 HTTP/1 或 HTTP/2。
pub(super) async fn drive<IO>(
    io: IO,
    h2: Option<H2Settings>,
    keep_alive: bool,
    connection: Connection,
) where
    IO: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let Connection {
        service,
        closing,
        scope,
        timeouts: (header_read_timeout, write_idle_timeout),
    } = connection;
    let io = WriteDeadline::new(io, write_idle_timeout);
    let upgraded = io.upgraded();
    if let Some(settings) = h2 {
        return drive_h2(TokioIo::new(io), service, &settings, &closing, scope).await;
    }
    // with_upgrades 保留 WebSocket 的 HTTP/1 upgrade：升级成交后这个 future 立刻返回，之后的连接归 child task 所有，不会把 HTTP 连接 drain 拖到 deadline。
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
        &closing,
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
    closing: &CancellationToken,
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
        closing,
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
    _closing: &CancellationToken,
    _scope: ConnectionScope,
) {
    tracing::error!(
        category = "io",
        protocol = "http",
        "HTTP/2 connection reached a build without feature http2"
    );
}

/// 停机、drain 启动与 HTTP/2 空闲至多触发一次 graceful shutdown（HTTP/1 关闭 keep-alive，HTTP/2 发送 GOAWAY）。
async fn run<C>(
    connection: C,
    graceful: impl Fn(Pin<&mut C>),
    closing: &CancellationToken,
    cancel: CancellationToken,
    idle: impl Future<Output = ()>,
    upgraded: &AtomicBool,
) where
    C: Future<Output = Result<(), hyper::Error>>,
{
    tokio::pin!(connection);
    tokio::pin!(idle);
    let mut signals = Signals::new(&cancel, closing);
    let mut closing = false;
    loop {
        tokio::select! {
            biased;
            signal = std::future::poll_fn(|context| signals.poll(context, closing)) => match signal {
                // 取消即 return：连接 future 在同一个 await 点被 drop，socket、handler 与 streaming body 一起释放，在途请求的 permit 随之交回。
                Signal::Cancel => return,
                Signal::Closing => {
                    closing = true;
                    graceful(connection.as_mut());
                }
            },
            result = connection.as_mut() => {
                // 连接 future 结束后 socket 只可能还被升级后的 WebSocket 持有。
                upgraded.store(true, Ordering::Release);
                if let Err(error) = result {
                    log_connection_error(&error);
                }
                return;
            }
            () = &mut idle, if !closing => {
                closing = true;
                graceful(connection.as_mut());
            }
        }
    }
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
