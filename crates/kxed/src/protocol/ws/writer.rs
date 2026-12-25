use crate::connection::{ConnectionTermination, validate_binary_frame};
use crate::outbound::{ClientFrameReceiver, ConnectionFrame};
use crate::protocol::accept::write_before_deadline;
use crate::protocol::connection::log_writer_reject;
use crate::topic::{event_json_category, event_websocket_text};
use futures_util::{Sink, SinkExt};
use kxed_core::http::ws::{CloseFrame, WsMessage};
use kxed_runtime::presence::ClientFrame;
use std::sync::Arc;
use std::time::Duration;
use tokio::time::MissedTickBehavior;

/// Ping 按固定节奏发出，出站繁忙时也不停：读泵的空闲期限靠对端回的 Pong 重置。
/// 对端已关闭时第一次写换来 RST，下一次写失败，writer 结束后 owner 终止连接。
pub(super) async fn ws_writer<S: Sink<WsMessage> + Unpin>(
    mut sink: S,
    mut receiver: ClientFrameReceiver,
    termination: Arc<ConnectionTermination>,
    ping_every: Duration,
) {
    let mut terminated = termination.subscribe();
    let mut ping = tokio::time::interval_at(tokio::time::Instant::now() + ping_every, ping_every);
    ping.set_missed_tick_behavior(MissedTickBehavior::Delay);
    loop {
        let queued = tokio::select! {
            queued = receiver.recv_or_terminate(&mut terminated) => match queued {
                Some(queued) => queued,
                None => break,
            },
            _ = ping.tick() => {
                let ping = sink.send(WsMessage::Ping(Default::default()));
                if !matches!(write_before_deadline(ping, "websocket").await, Some(Ok(()))) {
                    return;
                }
                continue;
            }
        };
        let (frame, _permits) = queued.into_parts();
        let message = match frame {
            ConnectionFrame::Shared(frame @ ClientFrame::Event { .. }) => {
                let text = match event_websocket_text(&frame) {
                    Ok(text) => text,
                    Err(error) => {
                        tracing::error!(
                            category = event_json_category(error),
                            status = "rejected",
                            handler = "writer",
                            protocol = "websocket",
                            lifecycle = "encode",
                            "protocol writer could not encode an event"
                        );
                        continue;
                    }
                };
                WsMessage::Text(text)
            }
            ConnectionFrame::Shared(frame @ ClientFrame::Bytes(_)) => {
                if let Err(reject) = validate_binary_frame(&frame) {
                    log_writer_reject("websocket", reject);
                    continue;
                }
                let ClientFrame::Bytes(bytes) = frame else {
                    unreachable!();
                };
                WsMessage::Binary(bytes)
            }
            ConnectionFrame::LocalWebSocketText(text) => WsMessage::Text(text),
        };
        if !matches!(
            write_before_deadline(sink.send(message), "websocket").await,
            Some(Ok(()))
        ) {
            return;
        }
    }
    let close = termination.close_frame().map(|(code, reason)| CloseFrame {
        code,
        reason: reason.into(),
    });
    let _ = write_before_deadline(sink.send(WsMessage::Close(close)), "websocket").await;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::outbound::ClientFrameSender;
    use crate::protocol::accept::{IDLE_LIVENESS_CHECK, PEER_UNRESPONSIVE_TIMEOUT};
    use kxed_core::http::ws::Utf8Bytes;
    use std::pin::Pin;
    use std::task::{Context, Poll};

    struct StalledPeer;

    impl Sink<WsMessage> for StalledPeer {
        type Error = std::convert::Infallible;

        fn poll_ready(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
            Poll::Pending
        }

        fn start_send(self: Pin<&mut Self>, _: WsMessage) -> Result<(), Self::Error> {
            Ok(())
        }

        fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
            Poll::Pending
        }

        fn poll_close(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
            Poll::Pending
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_peer_that_stops_reading_releases_the_writer_at_the_deadline() {
        let termination = ConnectionTermination::new();
        let (sender, receiver) = ClientFrameSender::channel(
            Arc::new(tokio::sync::Semaphore::new(1 << 20)),
            termination.clone(),
        );
        sender
            .try_send_local_websocket_text(Utf8Bytes::from_static("pending"))
            .unwrap();
        let started = tokio::time::Instant::now();
        let finished = tokio::time::timeout(
            PEER_UNRESPONSIVE_TIMEOUT * 3,
            ws_writer(
                StalledPeer,
                receiver,
                termination.clone(),
                IDLE_LIVENESS_CHECK,
            ),
        )
        .await;
        assert!(
            finished.is_ok(),
            "a stalled send must not hold the connection slot forever"
        );
        assert!(started.elapsed() >= PEER_UNRESPONSIVE_TIMEOUT);
    }

    /// 驱逐后 writer 仍可能花满写期限向慢读对端写 close，积压帧的预算不能等到那时才归还。
    #[tokio::test(start_paused = true)]
    async fn an_evicted_writer_returns_queued_budget_before_writing_close() {
        let termination = ConnectionTermination::new();
        let process = Arc::new(tokio::sync::Semaphore::new(1 << 20));
        let (sender, receiver) = ClientFrameSender::channel(process.clone(), termination.clone());
        for text in ["stale", "behind", "further behind"] {
            sender
                .try_send_local_websocket_text(Utf8Bytes::from_static(text))
                .unwrap();
        }
        tokio::time::advance(crate::outbound::OUTBOUND_STALL_LIMIT * 2).await;
        let writer = tokio::spawn(ws_writer(
            StalledPeer,
            receiver,
            termination.clone(),
            IDLE_LIVENESS_CHECK,
        ));
        for _ in 0..16 {
            tokio::task::yield_now().await;
        }

        assert!(!writer.is_finished(), "the close frame is still pending");
        assert_eq!(process.available_permits(), 1 << 20);
        writer.abort();
    }

    /// 对端已关闭的 socket 接受第一次写，第二次写才报错，与内核收到 RST 后的行为一致。
    struct DepartedPeer {
        pings: usize,
    }

    impl Sink<WsMessage> for DepartedPeer {
        type Error = std::io::Error;

        fn poll_ready(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
            Poll::Ready(Ok(()))
        }

        fn start_send(mut self: Pin<&mut Self>, message: WsMessage) -> Result<(), Self::Error> {
            assert!(
                matches!(message, WsMessage::Ping(_)),
                "only liveness pings are written"
            );
            self.pings += 1;
            if self.pings > 1 {
                return Err(std::io::ErrorKind::BrokenPipe.into());
            }
            Ok(())
        }

        fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
            Poll::Ready(Ok(()))
        }

        fn poll_close(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
            Poll::Ready(Ok(()))
        }
    }

    #[tokio::test(start_paused = true)]
    async fn an_idle_writer_pings_and_ends_once_the_departed_peer_fails_a_write() {
        let termination = ConnectionTermination::new();
        let (_sender, receiver) = ClientFrameSender::channel(
            Arc::new(tokio::sync::Semaphore::new(1 << 20)),
            termination.clone(),
        );
        let started = tokio::time::Instant::now();
        tokio::time::timeout(
            IDLE_LIVENESS_CHECK * 3,
            ws_writer(
                DepartedPeer { pings: 0 },
                receiver,
                termination.clone(),
                IDLE_LIVENESS_CHECK,
            ),
        )
        .await
        .expect("a push-only connection must not outlive its departed peer");
        assert!(started.elapsed() >= IDLE_LIVENESS_CHECK * 2);
    }

    #[derive(Clone, Default)]
    struct RecordingPeer(Arc<std::sync::Mutex<Vec<&'static str>>>);

    impl Sink<WsMessage> for RecordingPeer {
        type Error = std::convert::Infallible;

        fn poll_ready(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
            Poll::Ready(Ok(()))
        }

        fn start_send(self: Pin<&mut Self>, message: WsMessage) -> Result<(), Self::Error> {
            let kind = if matches!(message, WsMessage::Ping(_)) {
                "ping"
            } else {
                "data"
            };
            self.0.lock().unwrap().push(kind);
            Ok(())
        }

        fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
            Poll::Ready(Ok(()))
        }

        fn poll_close(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
            Poll::Ready(Ok(()))
        }
    }

    /// 持续推送的连接若只在出站空闲时发 Ping，对端不会回 Pong，读空闲期限会误关它。
    #[tokio::test(start_paused = true)]
    async fn pings_keep_their_cadence_while_outbound_traffic_flows() {
        let termination = ConnectionTermination::new();
        let (sender, receiver) = ClientFrameSender::channel(
            Arc::new(tokio::sync::Semaphore::new(1 << 20)),
            termination.clone(),
        );
        let peer = RecordingPeer::default();
        let every = Duration::from_secs(1);
        let writer = tokio::spawn(ws_writer(
            peer.clone(),
            receiver,
            termination.clone(),
            every,
        ));
        for _ in 0..50 {
            sender
                .try_send_local_websocket_text(Utf8Bytes::from_static("tick"))
                .unwrap();
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        let sent = peer.0.lock().unwrap().clone();
        assert!(sent.iter().filter(|kind| **kind == "data").count() >= 40);
        assert!(sent.iter().filter(|kind| **kind == "ping").count() >= 4);
        writer.abort();
    }
}
