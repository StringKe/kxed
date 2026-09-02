//! 握手任务体的合同：脚本化前任 + 本地 fabric 分发，覆盖 Retained 重试、
//! 启动静默期、epoch 绑定与视图变化时的放弃。

use super::super::*;
use super::{node, settings};
use crate::settings::ResidentSettings;
use crate::table::{ClaimAdmission, ResidentTable};
use crate::ResidentId;
use bytes::Bytes;
use kxed_fabric::{AskHandlerError, Envelope, MailboxHandler};
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::AtomicUsize;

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
    // placement 眼中的「本机」与 fabric 的真实身份刻意不同：`with_fixed_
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

fn fast_settings() -> ResidentSettings {
    ResidentSettings {
        placement_lease_ttl: Duration::from_millis(200),
        placement_claim_grace: Duration::from_millis(50),
        ..ResidentSettings::default()
    }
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
    let epoch = placement.view().epoch();
    let table = Arc::new(ResidentTable::new(4, 4_096));
    let key = room_key();
    assert!(matches!(
        table.claim_begin(&key, epoch),
        ClaimAdmission::Started
    ));

    let started = Instant::now();
    run_handshake(
        fabric,
        placement.clone(),
        table.clone(),
        key.clone(),
        fast_settings(),
    )
    .await;

    assert_eq!(placement.metrics().snapshot().claim_absent, 1);
    let quiet = fast_settings().placement_lease_ttl + fast_settings().placement_claim_grace;
    assert!(
        started.elapsed() >= quiet,
        "启动静默期必须覆盖本进程从未见过的前任"
    );
    // 同 epoch 放行且只放行一次；陈旧 epoch 的 Cleared 不放行，原地变成新一轮握手。
    assert!(matches!(
        table.claim_begin(&key, epoch),
        ClaimAdmission::Proceed
    ));
    assert!(matches!(
        table.claim_begin(&key, epoch),
        ClaimAdmission::Started
    ));
    table.claim_mark_cleared(&key, epoch);
    assert!(matches!(
        table.claim_begin(&key, epoch + 1),
        ClaimAdmission::Started
    ));
    assert!(matches!(
        table.claim_begin(&key, epoch + 1),
        ClaimAdmission::Pending
    ));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn run_handshake_abandons_when_the_view_changes_before_it_completes() {
    let handler = Arc::new(ScriptedRelease {
        calls: Arc::new(AtomicUsize::new(0)),
        script: vec![ResidentReleaseReply::Absent],
    });
    let fabric = FabricHandle::local_only(handler).await;
    let local = node(1);
    let predecessor = fabric.local_id();
    let placement = Arc::new(PlacementState::clustered(local, Instant::now()));
    let view = PlacementView::build(
        local,
        &placement.view(),
        &[(local, 1), (predecessor, 1)],
        false,
        Instant::now(),
    );
    placement.publish(view);
    let epoch = placement.view().epoch();
    let table = Arc::new(ResidentTable::new(4, 4_096));
    let key = room_key();
    assert!(matches!(
        table.claim_begin(&key, epoch),
        ClaimAdmission::Started
    ));
    let handshake = tokio::spawn(run_handshake(
        fabric,
        placement.clone(),
        table.clone(),
        key.clone(),
        fast_settings(),
    ));
    // 握手在静默期内：此时视图多出一个成员。
    tokio::time::sleep(Duration::from_millis(50)).await;
    let changed = PlacementView::build(
        local,
        &placement.view(),
        &[(local, 1), (predecessor, 1), (node(7), 1)],
        false,
        Instant::now(),
    );
    placement.publish(changed);
    handshake.await.expect("handshake task");

    assert_eq!(placement.metrics().snapshot().claim_stale, 1);
    assert!(matches!(
        table.claim_begin(&key, epoch),
        ClaimAdmission::Started
    ));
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
