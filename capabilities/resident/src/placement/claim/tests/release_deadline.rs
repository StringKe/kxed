//! 前任迟迟才回答或才让出：等满 `release_timeout` 才回的 Busy 要走退避重试，而不是超时成「可能已执行」；
//! 合法 Retained 数秒后才让出的前任，同一轮握手在截止前仍要再探测到它。

use super::super::*;
use super::{digest, node, room_key, room_round, settings, AskFuture};
use crate::wire::{self, ResidentReleaseOutcome, ResidentReleaseReply};
use kxed_fabric::{Envelope, MailboxHandler};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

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

/// `released_at` 之前前任的视图仍判定自己是 owner，回 Retained；之后回 Released。
struct ReleasesAt {
    released_at: Arc<Mutex<Instant>>,
}

impl MailboxHandler for ReleasesAt {
    fn on_tell(&self, _envelope: Envelope) {}

    fn on_ask(&self, _envelope: Envelope) -> AskFuture {
        let released_at = *self.released_at.lock().expect("release clock");
        let outcome = if Instant::now() >= released_at {
            ResidentReleaseOutcome::Released
        } else {
            ResidentReleaseOutcome::Retained
        };
        let reply = ResidentReleaseReply::new(outcome, 0);
        Box::pin(
            async move { Ok(wire::encode_bounded(&reply, wire::MAX_PAYLOAD).expect("reply fits")) },
        )
    }
}

/// 默认配置下前任可以合法 Retained 到约 4.5s。4s 时让出的前任，本轮握手在一个退避上限内探测到并清除；
/// 抖动随 key 而变，逐个 key 验证。
#[tokio::test(start_paused = true)]
async fn a_predecessor_releasing_after_four_seconds_is_cleared_in_the_same_round() {
    let settings = settings();
    let released_at = Arc::new(Mutex::new(Instant::now()));
    let fabric = FabricHandle::local_only(Arc::new(ReleasesAt {
        released_at: released_at.clone(),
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

    let rounds = 8u64;
    for round in 1..=rounds {
        let started = Instant::now();
        *released_at.lock().expect("release clock") = started + Duration::from_secs(4);
        let claim = ClaimRound {
            key: room_key(),
            digest: digest(&format!("room-{round}")),
            round,
        };
        let cleared = resolve_predecessor(
            &fabric,
            &placement,
            &FenceSource::new(),
            &claim,
            predecessor,
            started + claim_span(&settings),
            &settings,
        )
        .await;

        assert!(cleared, "round {round}");
        let waited = started.elapsed();
        assert!(
            waited <= Duration::from_secs(4) + backoff_ceiling(&settings),
            "round {round}: {waited:?}"
        );
    }
    let snapshot = placement.metrics().snapshot();
    assert_eq!(snapshot.claim_released, rounds);
    assert_eq!(snapshot.claim_timeout, 0);
}

/// 会越过 `deadline - reserve` 的退避提前到那一刻醒来；已在最后窗口内时照常截到截止。
#[tokio::test(start_paused = true)]
async fn a_backoff_reaching_past_the_last_probe_wakes_at_it() {
    let reserve = Duration::from_secs(1);
    let started = Instant::now();
    let deadline = started + Duration::from_secs(3);
    let tick = Duration::from_millis(1);

    back_off(deadline, reserve, Duration::from_millis(2_500)).await;
    let last_probe = deadline - reserve;
    assert!(Instant::now() >= last_probe && Instant::now() <= last_probe + tick);

    back_off(deadline, reserve, Duration::from_millis(1_500)).await;
    assert!(Instant::now() >= deadline && Instant::now() <= deadline + tick);
}
