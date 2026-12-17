use super::writer::{log_tcp_writer_result, tcp_writer};
use super::TcpReadTimeouts;
use super::{LengthPrefix, TcpDecoder, TcpEncoder, TcpFramer, TcpService};
use crate::connection::{ConnCtx, ConnInner, ConnectionOwnerGuard, ConnectionWire};
use crate::outbound::ClientFrameReceiver;
use crate::protocol::connection::{
    log_connection_drain_timeout, log_protocol_error, new_admitted_connection,
};
use crate::protocol::linger::linger_close;
use crate::protocol::tls::tcp_io::{PlainHalves, TcpHalves};
use crate::protocol::tls::TlsHandshake;
use crate::protocol::Tcp;
use crate::server::{wait_for_watch, ConnectionProtocol, Runtime, TcpFn};
use kxed_core::RequestContext;
use std::pin::Pin;
use std::sync::{Arc, Weak};
use std::task::{Context, Poll};
use tokio::io::{AsyncRead, ReadBuf};
use tokio::net::TcpStream;
use tokio::sync::{oneshot, watch};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;

/// handler 丢弃 `Tcp` 时把 read half 交回 owner：写端 shutdown 之后 socket 仍要能读，收尾才能读掉对端在途数据，不让带着未读数据的 close 发出 RST 冲掉已排队的尾帧。
struct ReturnedRead<R> {
    half: Option<R>,
    back: Option<oneshot::Sender<R>>,
}

impl<R: AsyncRead + Unpin> AsyncRead for ReturnedRead<R> {
    fn poll_read(
        self: Pin<&mut Self>,
        context: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        let half = self.get_mut().half.as_mut();
        Pin::new(half.expect("read half is present until drop")).poll_read(context, buf)
    }
}

impl<R> Drop for ReturnedRead<R> {
    fn drop(&mut self) {
        if let (Some(half), Some(back)) = (self.half.take(), self.back.take()) {
            let _ = back.send(half);
        }
    }
}

/// 一条已准入连接在握手之后需要的全部状态。
struct TcpConnection {
    ctx: ConnCtx,
    receiver: ClientFrameReceiver,
    handler: TcpFn,
    /// `None` 是默认分帧，写端走批量写的快速路径。
    framer: Option<Arc<dyn TcpFramer>>,
    max_frame_len: usize,
    read_timeouts: TcpReadTimeouts,
    scope: RequestContext,
    peer: std::net::SocketAddr,
    connection_shutdown: watch::Receiver<bool>,
    /// 连接 task 不持有 Runtime 的强引用，停机后 Runtime 能按时释放。
    runtime: Weak<Runtime>,
    lingers: TaskTracker,
    linger_cancel: CancellationToken,
}

pub(crate) fn spawn_tcp_accept(
    listener: tokio::net::TcpListener,
    service: TcpService,
    tls: Option<TlsHandshake>,
    runtime: Arc<Runtime>,
) -> JoinHandle<()> {
    let TcpService {
        handler,
        framer,
        max_frame_len,
        bind: _,
    } = service;
    let mut shutdown = runtime.shutdown_tx.subscribe();
    let read_timeouts = TcpReadTimeouts {
        first_frame: runtime.limits.tcp_first_frame_timeout,
        read_idle: runtime.limits.tcp_read_idle_timeout,
    };
    tokio::spawn(async move {
        loop {
            let accepted = tokio::select! {
                _ = wait_for_watch(&mut shutdown) => break,
                accepted = listener.accept() => accepted,
            };
            let (stream, peer) = match accepted {
                Ok(accepted) => accepted,
                Err(error) => {
                    if crate::protocol::accept::retry_after(&error, "tcp", &mut shutdown).await {
                        continue;
                    }
                    break;
                }
            };
            let admission =
                match runtime.try_admit_connection(ConnectionProtocol::Tcp, Some(peer.ip())) {
                    Ok(admission) => admission,
                    Err(_) => {
                        drop(stream);
                        continue;
                    }
                };
            crate::protocol::accept::enable_liveness_bounds(&stream, "tcp");
            // 业务 TCP 没有 HTTP 认证层，context 只携带 plugin state，identity 恒为 None。
            let request_id = runtime.next_request_id();
            let request =
                RequestContext::cancellable(request_id.clone(), runtime.plugin_state.clone());
            let scope = request.clone();
            let (ctx, receiver) = new_admitted_connection(
                &runtime,
                ConnectionWire::Binary,
                &admission,
                Some(request),
            );
            let connection = TcpConnection {
                ctx,
                receiver,
                handler: handler.clone(),
                framer: framer.clone(),
                max_frame_len,
                read_timeouts,
                scope,
                peer,
                connection_shutdown: runtime.shutdown_tx.subscribe(),
                runtime: Arc::downgrade(&runtime),
                lingers: runtime.http_lingers.clone(),
                linger_cancel: runtime.http_connection_cancel.clone(),
            };
            let task = serve_connection(stream, tls.clone(), connection);
            runtime.track_connection_task(
                task,
                ConnectionProtocol::Tcp,
                "connection",
                admission,
                request_id,
            );
        }
    })
}

/// TLS 握手在连接 task 里完成，慢握手不阻塞 accept；握手占用已准入的连接槽，同时受 `server.tcp.first_frame_timeout` 约束，因为握手期间对端同样没有发来首帧。
async fn serve_connection(stream: TcpStream, tls: Option<TlsHandshake>, connection: TcpConnection) {
    let _owner = ConnectionOwnerGuard(connection.ctx.inner.clone());
    let Some(tls) = tls else {
        let (read, write) = stream.into_split();
        return serve_halves::<PlainHalves>(read, write, connection).await;
    };
    serve_tls(stream, tls, connection).await;
}

#[cfg(any(feature = "tls", feature = "tls-ring"))]
async fn serve_tls(stream: TcpStream, tls: TlsHandshake, connection: TcpConnection) {
    use crate::protocol::tls::tcp_io::{split_tls, TlsHalves};
    let timeout = tls.timeout().min(connection.read_timeouts.first_frame);
    let mut shutdown = connection.connection_shutdown.clone();
    let accepted = tokio::select! {
        biased;
        _ = wait_for_watch(&mut shutdown) => None,
        accepted = tls.accept(stream, timeout) => accepted,
    };
    let Some(Ok((read, write))) = accepted.map(split_tls) else {
        return;
    };
    serve_halves::<TlsHalves>(read, write, connection).await;
}

#[cfg(not(any(feature = "tls", feature = "tls-ring")))]
async fn serve_tls(_stream: TcpStream, tls: TlsHandshake, _connection: TcpConnection) {
    match tls {}
}

async fn serve_halves<H: TcpHalves>(read: H::Read, write: H::Write, connection: TcpConnection) {
    let TcpConnection {
        ctx,
        receiver,
        handler,
        framer,
        max_frame_len,
        read_timeouts,
        scope,
        peer,
        connection_shutdown,
        runtime,
        lingers,
        linger_cancel,
    } = connection;
    // codec 工厂是用户代码：只为已准入且握手成功的连接执行，panic 只结束这条连接。
    let Some((decoder, encoder)) = new_codec(framer.as_deref(), &runtime) else {
        return;
    };
    let (read_back, mut returned_read) = oneshot::channel();
    let mut connection_close = ctx.inner.termination.subscribe();
    let mut task_shutdown = connection_shutdown.clone();
    let writer = tcp_writer(
        write,
        receiver,
        connection_close.clone(),
        encoder,
        max_frame_len,
    );
    tokio::pin!(writer);
    let socket = Tcp::new(
        Box::new(ReturnedRead::<H::Read> {
            half: Some(read),
            back: Some(read_back),
        }),
        decoder,
        max_frame_len,
        ctx.clone(),
        connection_shutdown,
        read_timeouts,
        Some(peer),
    );
    let run = kxed_core::within_handler_future(
        "tcp",
        kxed_core::audit::within_request(scope, async move { handler(socket).await }),
    );
    tokio::pin!(run);
    let mut stopping = false;
    // 停机时 `Tcp::recv` 停止返回新帧，在途 handler 在 `server.shutdown.connection_drain` 内收尾，写完队列后发 FIN。
    let (finished, cut) = loop {
        tokio::select! {
            biased;
            _ = wait_for_watch(&mut connection_close) => break (None, true),
            _ = wait_for_watch(&mut task_shutdown), if !stopping => stopping = true,
            result = &mut run => {
                if let Err(error) = result {
                    let request_id = ctx.request_context().map(RequestContext::request_id);
                    log_protocol_error("tcp", "connection", "finished", request_id, &error);
                }
                break (None, false);
            }
            finished = &mut writer => break (Some(finished), stopping),
        }
    };
    let stopping = stopping || *task_shutdown.borrow();
    if let Some(runtime) = runtime.upgrade() {
        runtime.shutdown_metrics.connection_closed(
            crate::server::metrics::shutdown::ShutdownSurface::Tcp,
            stopping,
            cut,
        );
    }
    ctx.inner.terminate();
    drop(ctx);
    let finished = match finished {
        Some(finished) => Some(finished),
        None => tokio::time::timeout(ConnInner::DRAIN_TIMEOUT, &mut writer)
            .await
            .map_err(|_| log_connection_drain_timeout("tcp"))
            .ok(),
    };
    let Some((write, result)) = finished else {
        return;
    };
    let shut_down = result.is_ok();
    log_tcp_writer_result(result);
    // handler 把 `Tcp` 挪进别的 task 时 read half 不在手里，不做 lingering close。
    if let (true, Ok(read)) = (shut_down, returned_read.try_recv()) {
        if let Some(stream) = H::rejoin(read, write) {
            linger_close(stream, &lingers, &linger_cancel);
        }
    }
}

type ConnectionCodec = (Box<dyn TcpDecoder>, Option<Box<dyn TcpEncoder>>);

/// 默认分帧没有 encoder：写端直接按 `u32le` 前缀批量写。
fn new_codec(framer: Option<&dyn TcpFramer>, runtime: &Weak<Runtime>) -> Option<ConnectionCodec> {
    let Some(framer) = framer else {
        return Some((Box::new(LengthPrefix), None));
    };
    let built = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        kxed_core::within_handler(|| (framer.decoder(), Some(framer.encoder())))
    }));
    if let (Err(_), Some(runtime)) = (&built, runtime.upgrade()) {
        runtime.handler_panicked("tcp", "codec", None);
    }
    built.ok()
}
