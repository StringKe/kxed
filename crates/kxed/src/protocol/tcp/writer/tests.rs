use super::custom::custom_tcp_writer;
use super::default::default_tcp_writer;
use super::{IDLE_LIVENESS_CHECK, TcpEncoder, TcpWriteHalf, log_tcp_writer_result};
use crate::AppErr;
use crate::connection::ConnectionTermination;
use crate::outbound::ClientFrameSender;
use crate::protocol::accept::PEER_UNRESPONSIVE_TIMEOUT;
use crate::protocol::support::EventCount;
use bytes::BytesMut;
use kxed_core::http::StatusCode;
use kxed_core::{CallFailure, FailureClass};
use kxed_runtime::fabric::Reject;
use kxed_runtime::presence::ClientFrame;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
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
