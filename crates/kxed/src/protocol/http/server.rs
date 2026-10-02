use super::deadline::WriteDeadline;
use super::linger::LingeringClose;
use crate::runtime::HTTP_CONNECTION_BUFFER_BYTES;
use crate::{wait_for_watch, AxumRouter, HttpConnectionLimit, HttpConnectionPermit};
use axum::extract::ConnectInfo;
use axum::response::IntoResponse;
use axum::Extension;
use hyper_util::rt::{TokioIo, TokioTimer};
use hyper_util::service::TowerToHyperService;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;
use tower_layer::Layer;

/// 返回的 JoinHandle 只拥有 accept 循环与 listener；每条连接由 `connections` tracker 拥有，
/// 因此停掉这个 task 不等于请求已经退出，停机必须另外 drain tracker。
/// 响应结束后的 lingering close 归 `lingers`：drain 等它但不把它计为被取消的连接。
pub(crate) fn serve(
    listener: TcpListener,
    router: AxumRouter,
    shutdown: watch::Receiver<bool>,
    connections: (TaskTracker, TaskTracker),
    cancel: CancellationToken,
    limit: HttpConnectionLimit,
) -> tokio::task::JoinHandle<std::io::Result<()>> {
    tokio::spawn(accept_loop(
        listener,
        router,
        shutdown,
        connections,
        cancel,
        limit,
    ))
}

async fn accept_loop(
    listener: TcpListener,
    router: AxumRouter,
    mut shutdown: watch::Receiver<bool>,
    (connections, lingers): (TaskTracker, TaskTracker),
    cancel: CancellationToken,
    limit: HttpConnectionLimit,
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
                connections.spawn(serve_connection(
                    stream,
                    peer,
                    router,
                    shutdown.clone(),
                    (lingers.clone(), cancel.clone()),
                    permit,
                    (limit.header_read_timeout(), limit.write_idle_timeout()),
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

async fn shutdown_signalled(mut shutdown: watch::Receiver<bool>) {
    wait_for_watch(&mut shutdown).await;
}

async fn serve_connection(
    stream: TcpStream,
    peer: SocketAddr,
    router: AxumRouter,
    shutdown: watch::Receiver<bool>,
    (lingers, cancel): (TaskTracker, CancellationToken),
    permit: HttpConnectionPermit,
    (header_read_timeout, write_idle_timeout): (Duration, Duration),
) {
    let keep_alive = !permit.probe_only();
    // 每连接注入 ConnectInfo，handler 才能拿到真实对端地址；否则限流 key 只能退回客户端可伪造的 header。
    let service = TowerToHyperService::new(Extension(ConnectInfo(peer)).layer(router));
    let io = WriteDeadline::new(
        LingeringClose::new(stream, lingers, cancel.clone()),
        write_idle_timeout,
    );
    let upgraded = io.upgraded();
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
    tokio::pin!(connection);
    let signal = shutdown_signalled(shutdown);
    tokio::pin!(signal);
    let mut graceful = false;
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
            () = &mut signal, if !graceful => {
                graceful = true;
                connection.as_mut().graceful_shutdown();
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
