use super::codec;
use crate::protocol::accept::write_before_deadline;
use crate::protocol::connection::{log_connection_drain_timeout, new_admitted_connection};
use crate::{
    wait_for_watch, AppErr, BytePermits, ClientFrameReceiver, ConnInner, ConnectionOwnerGuard,
    ConnectionProtocol, ConnectionWire, QueuedClientFrame, RequestContext, Runtime, Tcp,
    TcpDecoder, TcpFn, TcpFramer, MAX_TCP_PAYLOAD,
};
use axum::http::StatusCode;
use bytes::BytesMut;
use std::future::Future;
use std::sync::Arc;
use tokio::io::{AsyncWrite, AsyncWriteExt};
use tokio::sync::watch;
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
            // decoder 是用户代码，在 accept 循环里 panic 会让整个 listener 停止接新连接。
            let Some(decoder) = new_decoder(framer.as_ref(), &runtime) else {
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
                let socket = Tcp {
                    read,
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
                    result = kxed_core::audit::within_request(scope, handler(socket, ctx.clone())) => {
                        if let Err(error) = result {
                            tracing::error!(
                                category = "app_error",
                                status = error.status().as_u16(),
                                handler = "connection",
                                protocol = "tcp",
                                lifecycle = "finished",
                                "protocol handler failed"
                            );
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
    let built = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| framer.decoder()));
    if built.is_err() {
        runtime.handler_panicked("tcp", "decoder");
    }
    built.ok()
}

async fn tcp_writer(
    mut write: tokio::net::tcp::OwnedWriteHalf,
    mut receiver: ClientFrameReceiver,
    termination: watch::Receiver<bool>,
    framer: Arc<dyn TcpFramer>,
    default_framer: bool,
    max_frame_len: usize,
) -> std::result::Result<(), AppErr> {
    if default_framer {
        return default_tcp_writer(write, receiver, termination).await;
    }
    custom_tcp_writer(
        &mut write,
        &mut receiver,
        termination,
        framer,
        max_frame_len,
    )
    .await?;
    bounded_write(write.shutdown()).await?;
    Ok(())
}

async fn bounded_write<T>(write: impl Future<Output = std::io::Result<T>>) -> std::io::Result<T> {
    write_before_deadline(write, "tcp")
        .await
        .unwrap_or_else(|| {
            Err(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                "TCP peer did not accept output before the write deadline",
            ))
        })
}

async fn default_tcp_writer<W: AsyncWrite + Unpin>(
    mut write: W,
    mut receiver: ClientFrameReceiver,
    mut termination: watch::Receiver<bool>,
) -> std::result::Result<(), AppErr> {
    let mut frames = std::collections::VecDeque::with_capacity(codec::OUTBOUND_BATCH_FRAMES);
    let mut permits = Vec::with_capacity(codec::OUTBOUND_BATCH_FRAMES);
    loop {
        let Some(frame) = receiver.recv_or_terminate(&mut termination).await else {
            break;
        };
        queue_default_frame(frame, &mut frames, &mut permits)?;
        while frames.len() < codec::OUTBOUND_BATCH_FRAMES {
            let Some(frame) = receiver.try_recv_ready() else {
                break;
            };
            queue_default_frame(frame, &mut frames, &mut permits)?;
        }
        bounded_write(codec::write_outbound_batch(&mut write, &mut frames)).await?;
        permits.clear();
    }
    bounded_write(write.shutdown()).await?;
    Ok(())
}

fn queue_default_frame(
    queued: QueuedClientFrame,
    frames: &mut std::collections::VecDeque<codec::OutboundTcpFrame>,
    permits: &mut Vec<BytePermits>,
) -> std::result::Result<(), AppErr> {
    let (frame, frame_permits) = queued.into_parts();
    let bytes = frame.into_binary_payload()?;
    frames.push_back(codec::OutboundTcpFrame::length_prefixed(bytes)?);
    permits.push(frame_permits);
    Ok(())
}

async fn custom_tcp_writer(
    write: &mut tokio::net::tcp::OwnedWriteHalf,
    receiver: &mut ClientFrameReceiver,
    mut termination: watch::Receiver<bool>,
    framer: Arc<dyn TcpFramer>,
    max_frame_len: usize,
) -> std::result::Result<(), AppErr> {
    let mut framed = BytesMut::new();
    while let Some(queued) = receiver.recv_or_terminate(&mut termination).await {
        let (frame, _permits) = queued.into_parts();
        let bytes = frame.into_binary_payload()?;
        if bytes.len() > MAX_TCP_PAYLOAD {
            return Err(AppErr::new(
                StatusCode::BAD_REQUEST,
                "TCP frame payload exceeds 64KiB",
            ));
        }
        framed.clear();
        if let Err(error) = framer.encode(&bytes, &mut framed) {
            tracing::error!(
                category = "app_error",
                status = error.status().as_u16(),
                handler = "framer",
                protocol = "tcp",
                lifecycle = "encode",
                "protocol framer failed"
            );
            return Err(error);
        }
        if framed.is_empty() || framed.len() > max_frame_len {
            return Err(AppErr::new(
                StatusCode::BAD_REQUEST,
                format!(
                    "TcpFramer encoded {} bytes outside its 1..={} wire bound",
                    framed.len(),
                    max_frame_len
                ),
            ));
        }
        bounded_write(async {
            write.write_all(&framed).await?;
            write.flush().await
        })
        .await?;
    }
    Ok(())
}

fn log_tcp_writer_result(result: std::result::Result<(), AppErr>) {
    match result {
        Ok(()) => {}
        Err(error) => tracing::debug!(
            category = "app_error",
            status = error.status().as_u16(),
            handler = "writer",
            protocol = "tcp",
            lifecycle = "stopped",
            "protocol writer stopped"
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::accept::PEER_UNRESPONSIVE_TIMEOUT;
    use crate::{ClientFrameSender, ConnectionTermination};
    use kxed_presence::ClientFrame;

    #[tokio::test(start_paused = true)]
    async fn a_peer_that_stops_reading_fails_the_writer_at_the_deadline() {
        let termination = ConnectionTermination::new();
        let (sender, receiver) = ClientFrameSender::channel(
            Arc::new(tokio::sync::Semaphore::new(1 << 20)),
            termination.clone(),
        );
        let payload = bytes::Bytes::from(vec![7_u8; 16 * 1024]);
        let wire_bytes = payload.len() + 4;
        sender
            .try_send_admitted(ClientFrame::Bytes(payload), wire_bytes)
            .unwrap();
        let (write, _unread_peer) = tokio::io::duplex(64);
        let started = tokio::time::Instant::now();
        let finished = tokio::time::timeout(
            PEER_UNRESPONSIVE_TIMEOUT * 3,
            default_tcp_writer(write, receiver, termination.subscribe()),
        )
        .await
        .expect("a stalled write must not hold the connection slot forever");
        assert!(finished.is_err());
        assert!(started.elapsed() >= PEER_UNRESPONSIVE_TIMEOUT);
    }
}
