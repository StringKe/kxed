use crate::protocol::PEER_UNRESPONSIVE_TIMEOUT;
use std::fmt::Write as _;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

/// 排队帧超过写期限的两倍仍未轮到写出，即视为慢读连接。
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
    let _ = writeln!(output, "# TYPE kxed_outbound_stall_eviction_total counter");
    let _ = writeln!(
        output,
        "kxed_outbound_stall_eviction_total {}",
        EVICTIONS.load(Ordering::Relaxed)
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ClientFrameSender, ConnectionTermination};
    use axum::extract::ws::Utf8Bytes;
    use std::sync::Arc;

    fn channel(
        process: &Arc<tokio::sync::Semaphore>,
    ) -> (ClientFrameSender, crate::ClientFrameReceiver) {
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
        assert!(receiver.recv().await.is_none(), "eviction is permanent");
        assert!(receiver.try_recv_ready().is_none());
        drop(receiver);

        assert!(evictions() > before);
        assert_eq!(process.available_permits(), 1 << 20);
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
