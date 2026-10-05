use super::writer::{log_tcp_writer_result, tcp_writer};
use super::TcpReadTimeouts;
use crate::protocol::connection::{
    log_connection_drain_timeout, log_protocol_error, new_admitted_connection,
};
use crate::protocol::linger::linger_close;
use crate::{
    wait_for_watch, ConnInner, ConnectionOwnerGuard, ConnectionProtocol, ConnectionWire,
    LengthPrefixTcpFramer, RequestContext, Runtime, Tcp, TcpDecoder, TcpFn, TcpFramer,
};
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use tokio::io::{AsyncRead, ReadBuf};
use tokio::net::tcp::OwnedReadHalf;
use tokio::sync::oneshot;
use tokio::task::JoinHandle;

/// handler 丢弃 `Tcp` 时把 read half 交回 owner：写端 shutdown 之后 socket 仍要能读，
/// 收尾才能读掉对端在途数据，不让带着未读数据的 close 发出 RST 冲掉已排队的尾帧。
struct ReturnedRead {
    half: Option<OwnedReadHalf>,
    back: Option<oneshot::Sender<OwnedReadHalf>>,
}

impl AsyncRead for ReturnedRead {
    fn poll_read(
        self: Pin<&mut Self>,
        context: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        let half = self.get_mut().half.as_mut();
        Pin::new(half.expect("read half is present until drop")).poll_read(context, buf)
    }
}

impl Drop for ReturnedRead {
    fn drop(&mut self) {
        if let (Some(half), Some(back)) = (self.half.take(), self.back.take()) {
            let _ = back.send(half);
        }
    }
}

pub(crate) fn spawn_tcp_accept(
    listener: tokio::net::TcpListener,
    handler: TcpFn,
    framer: Option<Arc<dyn TcpFramer>>,
    runtime: Arc<Runtime>,
) -> JoinHandle<()> {
    let default_framer = framer.is_none();
    let framer = framer.unwrap_or_else(|| Arc::new(LengthPrefixTcpFramer));
    let max_frame_len = framer.max_frame_len();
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
            // decoder 是用户代码：先过准入，过载时不为必然被拒的连接执行它；panic 也不能带走 accept 循环。
            let Some(decoder) = new_decoder(framer.as_ref(), &runtime) else {
                drop(stream);
                continue;
            };
            crate::protocol::accept::enable_liveness_bounds(&stream, "tcp");
            let (read, write) = stream.into_split();
            let (read_back, mut returned_read) = oneshot::channel();
            let lingers = runtime.http_lingers.clone();
            let linger_cancel = runtime.http_connection_cancel.clone();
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
            let connection_shutdown = runtime.shutdown_tx.subscribe();
            let mut task_shutdown = connection_shutdown.clone();
            let framer = framer.clone();
            let handler = handler.clone();
            let task = async move {
                let _owner = ConnectionOwnerGuard(ctx.inner.clone());
                let mut connection_close = ctx.inner.termination.subscribe();
                let writer_close = connection_close.clone();
                let writer = tcp_writer(
                    write,
                    receiver,
                    writer_close,
                    framer,
                    default_framer,
                    max_frame_len,
                );
                tokio::pin!(writer);
                let handler_ctx = ctx.clone();
                let socket = Tcp::new(
                    Box::new(ReturnedRead {
                        half: Some(read),
                        back: Some(read_back),
                    }),
                    decoder,
                    max_frame_len,
                    ctx.clone(),
                    connection_shutdown,
                    read_timeouts,
                );
                let finished = tokio::select! {
                    biased;
                    _ = wait_for_watch(&mut connection_close) => None,
                    _ = wait_for_watch(&mut task_shutdown) => None,
                    result = kxed_core::within_handler_future(kxed_core::audit::within_request(
                        scope,
                        async move { handler(socket, handler_ctx).await },
                    )) => {
                        if let Err(error) = result {
                            let request_id = ctx.request_context().map(RequestContext::request_id);
                            log_protocol_error("tcp", "connection", "finished", request_id, &error);
                        }
                        None
                    },
                    finished = &mut writer => Some(finished),
                };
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
                    if let Ok(stream) = read.reunite(write) {
                        linger_close(stream, &lingers, &linger_cancel);
                    }
                }
            };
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

fn new_decoder(framer: &dyn TcpFramer, runtime: &Runtime) -> Option<Box<dyn TcpDecoder>> {
    let built = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        kxed_core::within_handler(|| framer.decoder())
    }));
    if built.is_err() {
        runtime.handler_panicked("tcp", "decoder", None);
    }
    built.ok()
}
