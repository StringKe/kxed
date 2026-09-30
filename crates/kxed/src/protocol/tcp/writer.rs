use super::codec;
use crate::protocol::accept::{peer_failed, write_before_deadline, IDLE_LIVENESS_CHECK};
use crate::{
    AppErr, BytePermits, ClientFrameReceiver, QueuedClientFrame, TcpFramer, MAX_TCP_PAYLOAD,
};
use axum::http::StatusCode;
use bytes::BytesMut;
use std::future::Future;
use std::sync::Arc;
use tokio::io::{AsyncWrite, AsyncWriteExt};
use tokio::net::tcp::OwnedWriteHalf;
use tokio::sync::watch;

pub(super) async fn tcp_writer(
    mut write: OwnedWriteHalf,
    mut receiver: ClientFrameReceiver,
    termination: watch::Receiver<bool>,
    framer: Arc<dyn TcpFramer>,
    default_framer: bool,
    max_frame_len: usize,
) -> std::result::Result<(), AppErr> {
    if default_framer {
        return default_tcp_writer(write, receiver, termination, socket_failed).await;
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

fn socket_failed(write: &OwnedWriteHalf) -> bool {
    peer_failed(write.as_ref())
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

/// 空闲到期且对端已失败时返回 `Departed`，writer 结束并由 owner 终止连接。
enum Idle<T> {
    Frame(T),
    Closed,
    Departed,
}

async fn next_frame<W>(
    receiver: &mut ClientFrameReceiver,
    termination: &mut watch::Receiver<bool>,
    write: &W,
    failed: &impl Fn(&W) -> bool,
) -> Idle<QueuedClientFrame> {
    loop {
        match tokio::time::timeout(IDLE_LIVENESS_CHECK, receiver.recv_or_terminate(termination))
            .await
        {
            Ok(Some(frame)) => return Idle::Frame(frame),
            Ok(None) => return Idle::Closed,
            Err(_) if failed(write) => return Idle::Departed,
            Err(_) => {}
        }
    }
}

async fn default_tcp_writer<W: AsyncWrite + Unpin>(
    mut write: W,
    mut receiver: ClientFrameReceiver,
    mut termination: watch::Receiver<bool>,
    failed: impl Fn(&W) -> bool,
) -> std::result::Result<(), AppErr> {
    let mut frames = std::collections::VecDeque::with_capacity(codec::OUTBOUND_BATCH_FRAMES);
    let mut permits = Vec::with_capacity(codec::OUTBOUND_BATCH_FRAMES);
    loop {
        let frame = match next_frame(&mut receiver, &mut termination, &write, &failed).await {
            Idle::Frame(frame) => frame,
            Idle::Closed => break,
            Idle::Departed => return Ok(()),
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
    write: &mut OwnedWriteHalf,
    receiver: &mut ClientFrameReceiver,
    mut termination: watch::Receiver<bool>,
    framer: Arc<dyn TcpFramer>,
    max_frame_len: usize,
) -> std::result::Result<(), AppErr> {
    let mut framed = BytesMut::new();
    loop {
        let queued = match next_frame(receiver, &mut termination, &*write, &socket_failed).await {
            Idle::Frame(queued) => queued,
            Idle::Closed => break,
            Idle::Departed => return Ok(()),
        };
        let (frame, _permits) = queued.into_parts();
        let bytes = frame.into_binary_payload()?;
        if bytes.len() > MAX_TCP_PAYLOAD {
            return Err(AppErr::new(
                StatusCode::BAD_REQUEST,
                "TCP frame payload exceeds 64KiB",
            ));
        }
        framed.clear();
        if let Err(error) = kxed_core::within_handler(|| framer.encode(&bytes, &mut framed)) {
            log_framer_encode_failed(&error);
            return Err(error);
        }
        // 越界输出是应用 framer 的缺陷而不是对端问题，必须与 encode 报错同级可见。
        if framed.is_empty() || framed.len() > max_frame_len {
            let error = AppErr::message(format!(
                "TcpFramer encoded {} bytes outside its 1..={} wire bound",
                framed.len(),
                max_frame_len
            ));
            log_framer_encode_failed(&error);
            return Err(error);
        }
        bounded_write(async {
            write.write_all(&framed).await?;
            write.flush().await
        })
        .await?;
    }
    Ok(())
}

fn log_framer_encode_failed(error: &AppErr) {
    tracing::error!(
        category = "app_error",
        status = error.status().as_u16(),
        handler = "framer",
        protocol = "tcp",
        lifecycle = "encode",
        "protocol framer failed"
    );
}

pub(super) fn log_tcp_writer_result(result: std::result::Result<(), AppErr>) {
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
    use std::sync::atomic::{AtomicBool, Ordering};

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
            default_tcp_writer(write, receiver, termination.subscribe(), |_| false),
        )
        .await
        .expect("a stalled write must not hold the connection slot forever");
        assert!(finished.is_err());
        assert!(started.elapsed() >= PEER_UNRESPONSIVE_TIMEOUT);
    }

    /// 只推送的 handler 不读 socket，对端离开只能由空闲 writer 的检查发现，连接槽随 writer 结束释放。
    #[tokio::test(start_paused = true)]
    async fn an_idle_writer_ends_once_the_peer_has_failed_and_not_before() {
        let termination = ConnectionTermination::new();
        let (_sender, receiver) = ClientFrameSender::channel(
            Arc::new(tokio::sync::Semaphore::new(1 << 20)),
            termination.clone(),
        );
        let (write, _peer) = tokio::io::duplex(64);
        let failed = AtomicBool::new(false);
        let writer = default_tcp_writer(write, receiver, termination.subscribe(), |_| {
            failed.load(Ordering::SeqCst)
        });
        tokio::pin!(writer);
        let alive = tokio::time::timeout(IDLE_LIVENESS_CHECK * 4, &mut writer).await;
        assert!(alive.is_err(), "a live idle peer keeps its connection");
        failed.store(true, Ordering::SeqCst);
        let started = tokio::time::Instant::now();
        tokio::time::timeout(IDLE_LIVENESS_CHECK * 2, &mut writer)
            .await
            .expect("a failed peer is found within one idle check")
            .unwrap();
        assert!(started.elapsed() <= IDLE_LIVENESS_CHECK);
    }
}
