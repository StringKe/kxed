use super::{codec, TcpEncoder};
use crate::outbound::{BytePermits, ClientFrameReceiver, QueuedClientFrame};
use crate::protocol::accept::{write_before_deadline, IDLE_LIVENESS_CHECK};
use crate::protocol::tls::tcp_io::TcpWriteHalf;
use crate::protocol::MAX_TCP_PAYLOAD;
use crate::AppErr;
use axum::http::StatusCode;
use bytes::BytesMut;
use kxed_fabric::Reject;
use std::future::Future;
use tokio::io::{AsyncWrite, AsyncWriteExt};
use tokio::sync::watch;

/// 交回 write half：写端正常 shutdown 后 owner 还要把它与 read half 合回，读掉对端的在途数据再关闭。
/// `encoder` 为 `None` 是默认分帧，走批量写的快速路径。
pub(super) async fn tcp_writer<W: TcpWriteHalf>(
    mut write: W,
    mut receiver: ClientFrameReceiver,
    termination: watch::Receiver<bool>,
    encoder: Option<Box<dyn TcpEncoder>>,
    max_frame_len: usize,
) -> (W, std::result::Result<(), AppErr>) {
    let result = match encoder {
        None => {
            default_tcp_writer(&mut write, receiver, termination, |write: &&mut W| {
                write.peer_failed()
            })
            .await
        }
        Some(encoder) => {
            custom_and_shutdown(
                &mut write,
                &mut receiver,
                termination,
                encoder,
                max_frame_len,
            )
            .await
        }
    };
    (write, result)
}

async fn custom_and_shutdown<W: TcpWriteHalf>(
    write: &mut W,
    receiver: &mut ClientFrameReceiver,
    termination: watch::Receiver<bool>,
    encoder: Box<dyn TcpEncoder>,
    max_frame_len: usize,
) -> std::result::Result<(), AppErr> {
    custom_tcp_writer(write, receiver, termination, encoder, max_frame_len).await?;
    bounded_write(write.shutdown()).await
}

/// 写超时已由 `write_before_deadline` 记 WARN；其余写失败来自对端停止读取、RST 或断开，
/// 属于对端问题，不走 `From<io::Error>`（那条转换按 handler 内部错误记 ERROR）。
async fn bounded_write<T>(
    write: impl Future<Output = std::io::Result<T>>,
) -> std::result::Result<T, AppErr> {
    match write_before_deadline(write, "tcp").await {
        Some(Ok(written)) => Ok(written),
        Some(Err(error)) => {
            tracing::debug!(
                category = "io",
                status = "failed",
                handler = "writer",
                protocol = "tcp",
                lifecycle = "write",
                kind = ?error.kind(),
                "peer stopped accepting output"
            );
            Err(AppErr::from(Reject::PeerDead))
        }
        None => Err(AppErr::from(Reject::PeerDead)),
    }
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

async fn custom_tcp_writer<W: TcpWriteHalf>(
    write: &mut W,
    receiver: &mut ClientFrameReceiver,
    mut termination: watch::Receiver<bool>,
    mut encoder: Box<dyn TcpEncoder>,
    max_frame_len: usize,
) -> std::result::Result<(), AppErr> {
    let mut framed = BytesMut::new();
    let failed = |write: &W| write.peer_failed();
    loop {
        let queued = match next_frame(receiver, &mut termination, &*write, &failed).await {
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
        if let Err(error) = kxed_core::within_handler(|| encoder.encode(bytes, &mut framed)) {
            log_framer_encode_failed(&error);
            return Err(error);
        }
        // 越界输出是应用 codec 的缺陷而不是对端问题，必须与 encode 报错同级可见。
        if framed.is_empty() || framed.len() > max_frame_len {
            let error = AppErr::wiring(format_args!(
                "TCP codec encoded {} bytes outside its 1..={} wire bound",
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
        handler = "codec",
        protocol = "tcp",
        lifecycle = "encode",
        "protocol codec failed"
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
    use crate::connection::ConnectionTermination;
    use crate::outbound::ClientFrameSender;
    use crate::protocol::accept::PEER_UNRESPONSIVE_TIMEOUT;
    use crate::protocol::support::EventCount;
    use kxed_core::{CallFailure, FailureClass};
    use kxed_presence::ClientFrame;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use tracing::Level;

    struct EmptyEncoder;

    impl TcpEncoder for EmptyEncoder {
        fn encode(&mut self, _: bytes::Bytes, _: &mut BytesMut) -> std::result::Result<(), AppErr> {
            Ok(())
        }
    }

    impl TcpWriteHalf for tokio::io::DuplexStream {
        fn peer_failed(&self) -> bool {
            false
        }
    }

    /// 输出越界是应用 codec 的缺陷，重发同一帧照样越界，而这一帧还没写出：结局已定且未执行。
    #[tokio::test]
    async fn a_codec_output_outside_the_wire_bound_is_a_settled_wiring_error() {
        let termination = ConnectionTermination::new();
        let (sender, mut receiver) = ClientFrameSender::channel(
            Arc::new(tokio::sync::Semaphore::new(1 << 20)),
            termination.clone(),
        );
        sender
            .try_send_admitted(ClientFrame::Bytes(bytes::Bytes::from_static(b"frame")), 9)
            .unwrap();
        let (mut write, _peer) = tokio::io::duplex(64);
        let error = custom_tcp_writer(
            &mut write,
            &mut receiver,
            termination.subscribe(),
            Box::new(EmptyEncoder),
            64,
        )
        .await
        .unwrap_err();
        assert_eq!(error.class(), FailureClass::Settled);
        assert!(!error.may_have_executed());
    }

    /// 对端断开属于对端问题：写失败结束 writer，但不按 handler 内部错误记 ERROR。
    #[tokio::test]
    async fn a_departed_peer_ends_the_writer_without_an_error_log() {
        let (subscriber, errors) = EventCount::at(Level::ERROR);
        let _subscriber = tracing::subscriber::set_default(subscriber);
        kxed_core::testing::pin_callsite_interest();
        let termination = ConnectionTermination::new();
        let (sender, receiver) = ClientFrameSender::channel(
            Arc::new(tokio::sync::Semaphore::new(1 << 20)),
            termination.clone(),
        );
        let payload = bytes::Bytes::from_static(b"frame");
        sender
            .try_send_admitted(ClientFrame::Bytes(payload), 9)
            .unwrap();
        let (write, peer) = tokio::io::duplex(64);
        drop(peer);
        let result = default_tcp_writer(write, receiver, termination.subscribe(), |_| false).await;
        let status = result.as_ref().err().map(AppErr::status);
        log_tcp_writer_result(result);
        assert_eq!(status, Some(StatusCode::SERVICE_UNAVAILABLE));
        assert_eq!(errors.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn a_writer_frame_reject_is_an_error_only_for_server_failures() {
        let (subscriber, errors) = EventCount::at(Level::ERROR);
        let _subscriber = tracing::subscriber::set_default(subscriber);
        kxed_core::testing::pin_callsite_interest();
        crate::protocol::connection::log_writer_reject("websocket", Reject::TooLarge);
        assert_eq!(errors.load(Ordering::SeqCst), 0);
        crate::protocol::connection::log_writer_reject("websocket", Reject::Encode);
        assert_eq!(errors.load(Ordering::SeqCst), 1);
    }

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

    /// 只推送的 handler 不读 socket，对端离开只能由空闲 writer 的检查发现，连接槽随 writer 结束释放。paused time 下耗时只随虚拟时钟推进，上界就是被测的一次空闲检查周期。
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
