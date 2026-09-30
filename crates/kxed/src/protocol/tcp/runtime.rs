use super::writer::{log_tcp_writer_result, tcp_writer};
use crate::protocol::connection::{
    log_connection_drain_timeout, log_protocol_error, new_admitted_connection,
};
use crate::{
    wait_for_watch, ConnInner, ConnectionOwnerGuard, ConnectionProtocol, ConnectionWire,
    RequestContext, Runtime, Tcp, TcpDecoder, TcpFn, TcpFramer,
};
use bytes::BytesMut;
use std::sync::Arc;
use tokio::task::JoinHandle;

pub(crate) fn spawn_tcp_accept(
    listener: tokio::net::TcpListener,
    handler: Option<TcpFn>,
    framer: Arc<dyn TcpFramer>,
    default_framer: bool,
    max_frame_len: usize,
    runtime: Arc<Runtime>,
) -> JoinHandle<()> {
    let mut shutdown = runtime.shutdown_tx.subscribe();
    tokio::spawn(async move {
        loop {
            let accepted = tokio::select! {
                _ = wait_for_watch(&mut shutdown) => break,
                accepted = listener.accept() => accepted,
            };
            let (stream, _) = match accepted {
                Ok(accepted) => accepted,
                Err(error) => {
                    if crate::protocol::accept::retry_after(&error, "tcp", &mut shutdown).await {
                        continue;
                    }
                    break;
                }
            };
            let Some(handler) = handler.clone() else {
                drop(stream);
                continue;
            };
            let admission = match runtime.try_admit_connection(ConnectionProtocol::Tcp) {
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
            // 业务 TCP 没有 HTTP 认证层，context 只携带 plugin state，identity 恒为 None。
            let request = RequestContext::cancellable(
                Arc::<str>::from(format!("tcp-{:016x}", runtime.presence.conns.alloc().0)),
                runtime.plugin_state.clone(),
            );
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
                let socket = Tcp {
                    read: Box::new(read),
                    buffer: BytesMut::new(),
                    decoder,
                    max_frame_len,
                    ctx: ctx.clone(),
                    shutdown: connection_shutdown,
                };
                let writer_finished = tokio::select! {
                    biased;
                    _ = wait_for_watch(&mut connection_close) => false,
                    _ = wait_for_watch(&mut task_shutdown) => false,
                    result = kxed_core::within_handler_future(kxed_core::audit::within_request(
                        scope,
                        async move { handler(socket, handler_ctx).await },
                    )) => {
                        if let Err(error) = result {
                            let request_id = ctx.request_context().map(RequestContext::request_id);
                            log_protocol_error("tcp", "connection", "finished", request_id, &error);
                        }
                        false
                    },
                    result = &mut writer => {
                        log_tcp_writer_result(result);
                        true
                    },
                };
                ctx.inner.terminate();
                drop(ctx);
                if !writer_finished {
                    match tokio::time::timeout(ConnInner::DRAIN_TIMEOUT, &mut writer).await {
                        Ok(result) => log_tcp_writer_result(result),
                        Err(_) => log_connection_drain_timeout("tcp"),
                    }
                }
            };
            runtime.track_connection_task(task, ConnectionProtocol::Tcp, "connection", admission);
        }
    })
}

fn new_decoder(framer: &dyn TcpFramer, runtime: &Runtime) -> Option<Box<dyn TcpDecoder>> {
    let built = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        kxed_core::within_handler(|| framer.decoder())
    }));
    if built.is_err() {
        runtime.handler_panicked("tcp", "decoder");
    }
    built.ok()
}
