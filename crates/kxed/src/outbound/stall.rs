use crate::protocol::PEER_UNRESPONSIVE_TIMEOUT;
use std::fmt::Write as _;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

/// 队首帧排队、或积压持续不低于公平份额，超过写期限的两倍即视为慢读连接。
pub(crate) const OUTBOUND_STALL_LIMIT: Duration =
    Duration::from_secs(2 * PEER_UNRESPONSIVE_TIMEOUT.as_secs());

static EVICTIONS: AtomicU64 = AtomicU64::new(0);

pub(super) fn record_eviction() {
    EVICTIONS.fetch_add(1, Ordering::Relaxed);
}

#[cfg(test)]
pub(crate) fn evictions() -> u64 {
    EVICTIONS.load(Ordering::Relaxed)
}

pub(crate) fn render_outbound_metrics(output: &mut String) {
    let _ = writeln!(
        output,
        "# HELP kxed_connection_stall_evict_total Connections evicted because their outbound queue stopped draining."
    );
    let _ = writeln!(output, "# TYPE kxed_connection_stall_evict_total counter");
    let _ = writeln!(
        output,
        "kxed_connection_stall_evict_total {}",
        EVICTIONS.load(Ordering::Relaxed)
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::connection::ConnectionTermination;
    use crate::outbound::{ClientFrameReceiver, ClientFrameSender, PROCESS_OUTBOUND_BYTE_CAPACITY};
    use kxed_core::http::ws::Utf8Bytes;
    use std::sync::Arc;

    fn channel(process: &Arc<tokio::sync::Semaphore>) -> (ClientFrameSender, ClientFrameReceiver) {
        ClientFrameSender::channel(process.clone(), ConnectionTermination::new())
    }

    #[tokio::test(start_paused = true)]
    async fn a_frame_queued_past_the_stall_limit_evicts_the_connection_and_frees_its_budget() {
        let process = Arc::new(tokio::sync::Semaphore::new(1 << 20));
        let (sender, mut receiver) = channel(&process);
        sender
            .try_send_local_websocket_text(Utf8Bytes::from_static("stale"))
            .unwrap();
        sender
            .try_send_local_websocket_text(Utf8Bytes::from_static("behind"))
            .unwrap();
        assert!(process.available_permits() < 1 << 20);
        tokio::time::advance(OUTBOUND_STALL_LIMIT + Duration::from_secs(1)).await;
        let before = evictions();

        assert!(receiver.recv().await.is_none());
        assert_eq!(
            process.available_permits(),
            1 << 20,
            "queued frames are released at eviction, not when the writer finally drops the receiver"
        );
        assert!(receiver.recv().await.is_none(), "eviction is permanent");
        assert!(receiver.try_recv_ready().is_none());

        assert!(evictions() > before);
        drop(receiver);
    }

    /// 读速恰好让队首帧每次都在期限内被取出，但积压一直维持在 1MiB：只看队首帧年龄永远不会驱逐它。
    #[tokio::test(start_paused = true)]
    async fn a_reader_that_only_keeps_pace_with_a_full_backlog_is_evicted() {
        let process = Arc::new(tokio::sync::Semaphore::new(PROCESS_OUTBOUND_BYTE_CAPACITY));
        let (sender, mut receiver) = channel(&process);
        let chunk = || Utf8Bytes::from("x".repeat(64 * 1024));
        while sender.try_send_local_websocket_text(chunk()).is_ok() {}
        let step = Duration::from_secs(5);
        let started = tokio::time::Instant::now();
        let mut delivered = 0_u32;
        loop {
            tokio::time::advance(step).await;
            let Some(frame) = receiver.try_recv_ready() else {
                break;
            };
            drop(frame);
            delivered += 1;
            assert!(
                u64::from(delivered) <= 2 * OUTBOUND_STALL_LIMIT.as_secs() / step.as_secs(),
                "never evicted"
            );
            sender.try_send_local_websocket_text(chunk()).unwrap();
        }

        assert!(
            delivered > 0,
            "the head frame never aged past the stall limit"
        );
        assert!(started.elapsed() > OUTBOUND_STALL_LIMIT);
        assert_eq!(
            sender.try_send_local_websocket_text(chunk()),
            Err(kxed_runtime::presence::FrameSendError::Closed)
        );
        assert_eq!(process.available_permits(), PROCESS_OUTBOUND_BYTE_CAPACITY);
    }

    #[tokio::test(start_paused = true)]
    async fn a_reader_that_empties_its_queue_is_never_evicted() {
        let process = Arc::new(tokio::sync::Semaphore::new(PROCESS_OUTBOUND_BYTE_CAPACITY));
        let (sender, mut receiver) = channel(&process);
        let chunk = || Utf8Bytes::from("x".repeat(64 * 1024));
        for _ in 0..(OUTBOUND_STALL_LIMIT.as_secs() / 5 * 2) {
            while sender.try_send_local_websocket_text(chunk()).is_ok() {}
            tokio::time::advance(Duration::from_secs(5)).await;
            while receiver.try_recv_ready().is_some() {}
            assert!(!kxed_runtime::presence::FrameSink::is_closed(&sender));
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_send_waiting_for_the_process_budget_leaves_the_remainder_to_try_send() {
        let process = Arc::new(tokio::sync::Semaphore::new(100 * 1024));
        let (holder, mut held) = channel(&process);
        holder
            .try_send_local_websocket_text(Utf8Bytes::from("x".repeat(90 * 1024)))
            .unwrap();
        let (waiter, _waiter_queue) = channel(&process);
        let waiting = tokio::spawn(async move {
            waiter
                .send_local_websocket_text(Utf8Bytes::from("y".repeat(64 * 1024)))
                .await
        });
        tokio::task::yield_now().await;
        assert!(!waiting.is_finished());
        assert_eq!(process.available_permits(), 10 * 1024);

        let (other, _other_queue) = channel(&process);
        assert_eq!(
            other.try_send_local_websocket_text(Utf8Bytes::from("z".repeat(8 * 1024))),
            Ok(())
        );
        drop(held.recv().await);
        assert_eq!(waiting.await.unwrap(), Ok(()));
        assert_eq!(process.available_permits(), (100 - 8 - 64) * 1024);
    }

    #[tokio::test(start_paused = true)]
    async fn a_draining_queue_within_the_limit_is_delivered() {
        let process = Arc::new(tokio::sync::Semaphore::new(1 << 20));
        let (sender, mut receiver) = channel(&process);
        sender
            .try_send_local_websocket_text(Utf8Bytes::from_static("fresh"))
            .unwrap();
        tokio::time::advance(OUTBOUND_STALL_LIMIT - Duration::from_secs(1)).await;
        assert!(receiver.recv().await.is_some());
    }
}
