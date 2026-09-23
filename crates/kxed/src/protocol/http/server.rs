use crate::{wait_for_watch, AxumRouter};
use axum::extract::ConnectInfo;
use axum::Extension;
use hyper_util::rt::TokioIo;
use hyper_util::service::TowerToHyperService;
use std::net::SocketAddr;
use std::time::Duration;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;
use tower_layer::Layer;

/// accept 拿到非连接类错误（典型是 EMFILE）时退避重试：立刻重试会把 CPU 打满，
/// 直接退出又会让进程失去 listener 却仍然对外声明可用。
const ACCEPT_ERROR_BACKOFF: Duration = Duration::from_secs(1);

/// 返回的 JoinHandle 只拥有 accept 循环与 listener；每条连接由 `connections` tracker 拥有，
/// 因此停掉这个 task 不等于请求已经退出，停机必须另外 drain tracker。
pub(crate) fn serve(
    listener: TcpListener,
    router: AxumRouter,
    shutdown: watch::Receiver<bool>,
    connections: TaskTracker,
    cancel: CancellationToken,
) -> tokio::task::JoinHandle<std::io::Result<()>> {
    tokio::spawn(accept_loop(listener, router, shutdown, connections, cancel))
}

async fn accept_loop(
    listener: TcpListener,
    router: AxumRouter,
    mut shutdown: watch::Receiver<bool>,
    connections: TaskTracker,
    cancel: CancellationToken,
) -> std::io::Result<()> {
    loop {
        let accepted = tokio::select! {
            biased;
            () = wait_for_watch(&mut shutdown) => break,
            accepted = listener.accept() => accepted,
        };
        match accepted {
            Ok((stream, peer)) => {
                connections.spawn(serve_connection(
                    stream,
                    peer,
                    router.clone(),
                    shutdown.clone(),
                    cancel.clone(),
                ));
            }
            Err(error) => {
                if is_connection_error(&error) {
                    continue;
                }
                log_accept_error(&error);
                tokio::select! {
                    biased;
                    () = wait_for_watch(&mut shutdown) => break,
                    () = tokio::time::sleep(ACCEPT_ERROR_BACKOFF) => {}
                }
            }
        }
    }
    // 循环退出即 drop listener，端口在停机的第一段就释放；已建连接继续由 tracker 拥有到 drain。
    drop(listener);
    Ok(())
}

async fn shutdown_signalled(mut shutdown: watch::Receiver<bool>) {
    wait_for_watch(&mut shutdown).await;
}

async fn serve_connection(
    stream: TcpStream,
    peer: SocketAddr,
    router: AxumRouter,
    shutdown: watch::Receiver<bool>,
    cancel: CancellationToken,
) {
    // 每连接注入 ConnectInfo，handler 才能拿到真实对端地址；否则限流 key 只能退回客户端可伪造的 header。
    let service = TowerToHyperService::new(Extension(ConnectInfo(peer)).layer(router));
    // with_upgrades 保留 WebSocket 的 HTTP/1 upgrade：升级成交后这个 future 立刻返回，
    // 之后的连接归 child task 所有，不会把 HTTP 连接 drain 拖到 deadline。
    let connection = hyper::server::conn::http1::Builder::new()
        .serve_connection(TokioIo::new(stream), service)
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

fn is_connection_error(error: &std::io::Error) -> bool {
    matches!(
        error.kind(),
        std::io::ErrorKind::ConnectionRefused
            | std::io::ErrorKind::ConnectionAborted
            | std::io::ErrorKind::ConnectionReset
    )
}

fn log_accept_error(error: &std::io::Error) {
    tracing::error!(
        category = "io",
        status = "retrying",
        handler = "listener",
        protocol = "http",
        lifecycle = "accept",
        error = %error,
        "HTTP listener could not accept a connection"
    );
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
