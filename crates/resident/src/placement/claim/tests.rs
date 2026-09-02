use super::*;
use crate::settings::ResidentSettings;
use crate::table::{ClaimAdmission, ResidentTable};
use crate::ResidentId;
use bytes::Bytes;
use kxed_fabric::placement::key_digest;
use kxed_fabric::{AskHandlerError, Envelope, MailboxHandler};
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::AtomicUsize;

fn node(id: u128) -> NodeId {
    NodeId(id)
}

fn digest(id: &str) -> [u8; 16] {
    key_digest("kxed.resident.tests.claim", id)
}

fn settings() -> ResidentSettings {
    ResidentSettings {
        placement_lease_ttl: Duration::from_secs(3),
        placement_claim_grace: Duration::from_secs(1),
        ..ResidentSettings::default()
    }
}

#[test]
fn skip_probe_when_local_is_the_only_candidate() {
    let local = node(1);
    let state = PlacementState::clustered(local, Instant::now());
    let now = Instant::now();
    let view = PlacementView::build(local, &state.view(), &[(local, 1)], false, now);
    state.publish(view);
    // 刚发布也算数：候选集里只有本机，第一条短路条件与「视图是否稳定」
    // 无关。
    assert!(can_skip_probe(&state, &settings(), now));
    assert_eq!(state.metrics().snapshot().claim_skipped, 1);
}

#[test]
fn does_not_skip_right_after_a_multi_candidate_view_changes() {
    let local = node(1);
    let state = PlacementState::clustered(local, Instant::now());
    let now = Instant::now();
    let view = PlacementView::build(
        local,
        &state.view(),
        &[(local, 1), (node(2), 1)],
        false,
        now,
    );
    state.publish(view);
    assert!(!can_skip_probe(&state, &settings(), now));
    assert_eq!(state.metrics().snapshot().claim_skipped, 0);
}

#[test]
fn skips_one_nanosecond_after_the_view_has_been_stable_long_enough() {
    let local = node(1);
    let now = Instant::now();
    let state = PlacementState::clustered(local, now);
    let view = PlacementView::build(
        local,
        &state.view(),
        &[(local, 1), (node(2), 1)],
        false,
        now,
    );
    state.publish(view);
    let settings = settings();
    let boundary = now + settings.placement_lease_ttl + settings.placement_claim_grace;

    assert!(!can_skip_probe(
        &state,
        &settings,
        boundary - Duration::from_nanos(1)
    ));
    assert!(can_skip_probe(&state, &settings, boundary));
}

#[test]
fn predecessors_dedupe_recent_and_join_terms_and_exclude_local() {
    let local = node(1);
    let key = digest("room-1");
    let t0 = Instant::now();
    let previous = PlacementView::bootstrap(local, t0);
    // 抖动：node(2) 曾经在视图里，随后离开；当前视图只剩 local 和 node(3)。
    let with_two = PlacementView::build(local, &previous, &[(local, 1), (node(2), 1)], false, t0);
    let with_three = PlacementView::build(
        local,
        &with_two,
        &[(local, 1), (node(3), 1)],
        false,
        t0 + Duration::from_millis(1),
    );

    let found = predecessors(&with_three, &key, local);
    assert!(!found.contains(&local));
    // 两个来源（历史 recent 快照、当前视图去掉本机）分别覆盖 node(2) 与
    // node(3) 是否会成为赢家；无论哪一个成为赢家，都必须出现在结果里且
    // 不重复。
    let expected_from_recent = hrw_winner(key, &[node(2)]);
    let expected_from_join = hrw_winner(key, &[node(3)]);
    for winner in [expected_from_recent, expected_from_join]
        .into_iter()
        .flatten()
    {
        assert_eq!(found.iter().filter(|&&n| n == winner).count(), 1);
    }
}

type AskFuture = Pin<Box<dyn Future<Output = Result<Bytes, AskHandlerError>> + Send>>;

/// 按脚本依次回复的假前任：把 `Dest::Node(predecessor)` 指向 fabric 自己的
/// `local_id`，让 `ask` 走本地分发而不需要真实网络或 gossip。
struct ScriptedRelease {
    calls: Arc<AtomicUsize>,
    script: Vec<ResidentReleaseReply>,
}

impl MailboxHandler for ScriptedRelease {
    fn on_tell(&self, _envelope: Envelope) {}

    fn on_ask(&self, _envelope: Envelope) -> AskFuture {
        let index = self
            .calls
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let reply = *self
            .script
            .get(index)
            .unwrap_or_else(|| self.script.last().expect("non-empty script"));
        Box::pin(
            async move { Ok(wire::encode_bounded(&reply, wire::MAX_PAYLOAD).expect("reply fits")) },
        )
    }
}

fn room_key() -> ResidentKey {
    ResidentKey {
        kind: 40_900,
        id: ResidentId::new("room-1").expect("valid id"),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn retained_replies_are_never_treated_as_cleared_and_the_gate_keeps_retrying() {
    let calls = Arc::new(AtomicUsize::new(0));
    let handler = Arc::new(ScriptedRelease {
        calls: calls.clone(),
        script: vec![
            ResidentReleaseReply::Retained,
            ResidentReleaseReply::Retained,
            ResidentReleaseReply::Released,
        ],
    });
    let fabric = FabricHandle::local_only(handler).await;
    // placement 眼中的「本机」与 fabric 的真实身份刻意不同——`with_fixed_
    // foreign`（`placement/tests.rs`）已经证明这条解耦对测试是安全的。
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
    );
    placement.publish(view);
    let key = room_key();
    let deadline = Instant::now() + Duration::from_secs(5);

    let cleared = resolve_predecessor(
        &fabric,
        &placement,
        &key,
        predecessor,
        deadline,
        &settings(),
    )
    .await;

    assert!(cleared);
    assert_eq!(calls.load(std::sync::atomic::Ordering::Relaxed), 3);
    let snapshot = placement.metrics().snapshot();
    assert_eq!(snapshot.claim_retained, 2);
    assert_eq!(snapshot.claim_released, 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn run_handshake_clears_the_claim_set_once_every_predecessor_replies() {
    let handler = Arc::new(ScriptedRelease {
        calls: Arc::new(AtomicUsize::new(0)),
        script: vec![ResidentReleaseReply::Absent],
    });
    let fabric = FabricHandle::local_only(handler).await;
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
    );
    placement.publish(view);
    let table = Arc::new(ResidentTable::new(4, 4_096));
    let key = room_key();
    let digest = digest("room-1");
    assert!(matches!(table.claim_begin(&key), ClaimAdmission::Started));

    run_handshake(
        fabric,
        placement.clone(),
        table.clone(),
        key.clone(),
        digest,
        settings(),
    )
    .await;

    assert_eq!(placement.metrics().snapshot().claim_absent, 1);
    assert!(matches!(table.claim_begin(&key), ClaimAdmission::Proceed));
}

#[tokio::test(start_paused = true)]
async fn unreachable_predecessor_is_not_cleared_one_millisecond_before_its_lease_expires() {
    struct NeverAsked;
    impl MailboxHandler for NeverAsked {
        fn on_tell(&self, _envelope: Envelope) {}
        fn on_ask(&self, _envelope: Envelope) -> AskFuture {
            Box::pin(async { panic!("unreachable predecessor must never actually answer") })
        }
    }
    let fabric = FabricHandle::local_only(Arc::new(NeverAsked)).await;
    // 从未连接过的 NodeId：`Dest::Node(predecessor)` 必然拿不到 session，
    // `ask` 会以 `AskErr::NoRoute` 收场，模拟「联系不上」而不需要真实网络。
    let predecessor = node(999);
    let local = node(1);
    let departed_at = Instant::now();
    let placement = Arc::new(PlacementState::clustered(local, departed_at));
    let with_predecessor = PlacementView::build(
        local,
        &placement.view(),
        &[(local, 1), (predecessor, 1)],
        false,
        departed_at,
    );
    placement.publish(with_predecessor);
    tokio::time::advance(Duration::from_millis(1)).await;
    let after = PlacementView::build(
        local,
        &placement.view(),
        &[(local, 1)],
        false,
        Instant::now(),
    );
    let recorded_departure = after.left_at(predecessor).expect("departure recorded");
    placement.publish(after);

    let settings = settings();
    let safe_at =
        recorded_departure + settings.placement_lease_ttl + settings.placement_claim_grace;
    let key = room_key();
    let handle = tokio::spawn({
        let placement = placement.clone();
        let deadline = safe_at + Duration::from_secs(10);
        async move {
            resolve_predecessor(&fabric, &placement, &key, predecessor, deadline, &settings).await
        }
    });

    // 推进到刚好差 1 毫秒：门控绝不能提前放行。
    let almost = safe_at
        .saturating_duration_since(Instant::now())
        .saturating_sub(Duration::from_millis(1));
    tokio::time::advance(almost).await;
    tokio::task::yield_now().await;
    assert!(!handle.is_finished());

    // 跨过边界：立刻放行，且计入 lease_wait。
    tokio::time::advance(Duration::from_millis(2)).await;
    assert!(handle.await.expect("task did not panic"));
    assert_eq!(placement.metrics().snapshot().claim_lease_wait, 1);
}
