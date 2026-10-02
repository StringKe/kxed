//! 前任等满 `release_timeout` 才回答 Busy：发起方的 ask 必须比它活得久，
//! Busy 才会走退避重试，而不是超时成「可能已执行」放弃整轮握手。

use super::super::*;
use super::{node, room_round, settings, AskFuture};
use crate::wire::{self, ResidentReleaseOutcome, ResidentReleaseReply};
use kxed_fabric::{Envelope, MailboxHandler};
use std::sync::atomic::{AtomicUsize, Ordering};

/// 首次询问按被请求方的真实节奏等满 `release_timeout` 再回 Busy，之后的询问回 Released。
struct SlowBusy {
    calls: Arc<AtomicUsize>,
    wait: Duration,
}

impl MailboxHandler for SlowBusy {
    fn on_tell(&self, _envelope: Envelope) {}

    fn on_ask(&self, _envelope: Envelope) -> AskFuture {
        let first = self.calls.fetch_add(1, Ordering::Relaxed) == 0;
        let wait = self.wait;
        Box::pin(async move {
            let outcome = if first {
                tokio::time::sleep(wait).await;
                ResidentReleaseOutcome::Busy
            } else {
                ResidentReleaseOutcome::Released
            };
            let reply = ResidentReleaseReply::new(outcome, 0);
            Ok(wire::encode_bounded(&reply, wire::MAX_PAYLOAD).expect("reply fits"))
        })
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_busy_reply_after_the_full_release_window_is_retried_not_abandoned() {
    let settings = settings();
    let calls = Arc::new(AtomicUsize::new(0));
    let fabric = FabricHandle::local_only(Arc::new(SlowBusy {
        calls: calls.clone(),
        wait: settings.placement_release_timeout + Duration::from_millis(50),
    }))
    .await;
    let local = node(1);
    let predecessor = fabric.local_id();
    let placement = Arc::new(PlacementState::clustered(local, Instant::now()));
    let now = Instant::now();
    let view = PlacementView::build(
        local,
        &placement.view(),
        &[(local, 1), (predecessor, 1)],
        false,
        now,
        now,
    );
    placement.publish(view);

    let cleared = resolve_predecessor(
        &fabric,
        &placement,
        &FenceSource::new(),
        &room_round(1),
        predecessor,
        Instant::now() + Duration::from_secs(4),
        &settings,
    )
    .await;

    assert!(cleared, "a live predecessor's Busy must lead to a retry");
    assert_eq!(calls.load(Ordering::Relaxed), 2);
    let snapshot = placement.metrics().snapshot();
    assert_eq!(snapshot.claim_retained, 1);
    assert_eq!(snapshot.claim_released, 1);
}
