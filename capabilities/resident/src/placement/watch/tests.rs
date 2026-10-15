//! 差分 sweep 的连续性合同：一次视图变化之后，有界轮转必须在若干个 tick 内
//! 覆盖全部激活 slot，而不是只跑一轮就停——超过一轮上限的实体否则会与新
//! owner 上的实例长期并存。

use super::*;
use crate::ownership::OwnershipGuard;
use crate::table::{ResidentKey, ResidentSlot, ShutdownSignal};
use crate::ResidentId;
use kxed_core::plugin::PluginStopSignal;
use kxed_fabric::{AskHandlerError, Envelope, MailboxHandler, NodeId};
use std::pin::Pin;
use std::sync::{Arc, OnceLock};
use tokio::sync::{mpsc, Notify};

const LIMIT: usize = 3;

fn install(table: &ResidentTable, index: u16) -> Arc<Notify> {
    let id = ResidentId::new(format!("room-{index}")).expect("valid id");
    let digest = ResidentTable::digest_of("kxed.resident.tests.watch", id.as_str());
    let key = ResidentKey {
        kind: 40_700 + u64::from(index),
        id,
    };
    let (instance, id_bytes) = table.try_reserve(8).expect("capacity");
    // 不 spawn actor：sweep 只发 relocate 信号，收不收得到由 actor 自己决定，
    // 这里断言的是「谁被通知到」而不是「谁真的停用了」。
    let (inbox, _receiver) = mpsc::channel(1);
    let relocate = Arc::new(Notify::new());
    let handed = relocate.clone();
    table
        .insert_if_absent(
            key,
            &digest,
            || true,
            move || {
                ResidentSlot::new(
                    inbox,
                    Arc::new(ShutdownSignal::default()),
                    handed,
                    Arc::new(OwnershipGuard::new()),
                    u64::from(index),
                    digest,
                    0,
                    Arc::new(OnceLock::new()),
                    instance,
                    id_bytes,
                )
            },
        )
        .expect("guard admits the slot");
    relocate
}

async fn was_notified(notify: &Notify) -> bool {
    tokio::time::timeout(Duration::from_millis(20), notify.notified())
        .await
        .is_ok()
}

fn foreign_view(local: NodeId, owner: NodeId) -> PlacementView {
    let now = Instant::now();
    let bootstrap = PlacementView::bootstrap(local, now);
    PlacementView::build(local, &bootstrap, &[(owner, 1)], false, now, now)
}

#[tokio::test]
async fn one_bounded_pass_does_not_finish_and_the_rotation_covers_every_slot() {
    let table = ResidentTable::new(16, 4_096);
    let signals: Vec<Arc<Notify>> = (0..7).map(|index| install(&table, index)).collect();
    let view = foreign_view(NodeId(1), NodeId(2));

    assert!(
        !sweep_yield(&view, &table, LIMIT),
        "7 个 slot 不可能被一轮 limit=3 的采样覆盖完"
    );
    let mut passes = 1;
    while !sweep_yield(&view, &table, LIMIT) {
        passes += 1;
        assert!(passes < 10, "轮转必须在有界次数内收敛");
    }
    for (index, signal) in signals.iter().enumerate() {
        assert!(
            was_notified(signal).await,
            "slot {index} 从未被标记 relocate"
        );
    }
}

/// 轮内新装的 slot 本轮不采、下一轮才轮到，这是 `sample_active` 把整轮代价压到
/// O(n) 的代价：视图发布早于本轮快照，之后落表的 slot 已经通过 `route()` 的提交点
/// 复核，归属安全由那道闸门承担，不由 sweep 承担。
#[tokio::test]
async fn slots_installed_after_the_snapshot_are_covered_by_the_next_round() {
    let table = ResidentTable::new(32, 4_096);
    let early: Vec<Arc<Notify>> = (0..7).map(|index| install(&table, index)).collect();
    let view = foreign_view(NodeId(1), NodeId(2));

    assert!(!sweep_yield(&view, &table, LIMIT));
    let late: Vec<Arc<Notify>> = (10..14).map(|index| install(&table, index)).collect();
    let mut passes = 1;
    while !sweep_yield(&view, &table, LIMIT) {
        passes += 1;
        assert!(passes < 20, "轮转必须在有界次数内收敛");
    }
    for (index, signal) in early.iter().enumerate() {
        assert!(
            was_notified(signal).await,
            "本轮开始时已在册的 slot {index} 从未被标记 relocate"
        );
    }
    for (index, signal) in late.iter().enumerate() {
        assert!(
            !was_notified(signal).await,
            "快照之后新装的 slot {index} 不该在本轮被采样"
        );
    }

    table.begin_sweep_round();
    let mut passes = 0;
    while !sweep_yield(&view, &table, LIMIT) {
        passes += 1;
        assert!(passes < 20, "轮转必须在有界次数内收敛");
    }
    for (index, signal) in late.iter().enumerate() {
        assert!(
            was_notified(signal).await,
            "下一轮漏掉了轮内新装的 slot {index}"
        );
    }
}

#[tokio::test]
async fn slots_that_still_belong_here_are_never_asked_to_yield() {
    let table = ResidentTable::new(16, 4_096);
    let local = NodeId(1);
    let signals: Vec<Arc<Notify>> = (0..4).map(|index| install(&table, index)).collect();
    let view = foreign_view(local, local);

    assert!(sweep_yield(&view, &table, 16));
    for signal in &signals {
        assert!(!was_notified(signal).await);
    }
}

/// 零时长 timeout 先轮询一次内层 future，只读出 sweep 已存下的 relocate permit，不等待。
async fn drain_notified(signals: &[Arc<Notify>]) -> usize {
    let mut notified = 0;
    for signal in signals {
        if tokio::time::timeout(Duration::ZERO, signal.notified())
            .await
            .is_ok()
        {
            notified += 1;
        }
    }
    notified
}

#[tokio::test]
async fn each_sweep_pass_yields_at_most_the_production_limit() {
    let total = 2 * MAX_YIELD_SWEEP + 1;
    let table = ResidentTable::new(total, 1 << 20);
    let signals: Vec<Arc<Notify>> = (0..total)
        .map(|index| install(&table, index as u16))
        .collect();
    let view = foreign_view(NodeId(1), NodeId(2));

    assert!(!sweep_yield(&view, &table, MAX_YIELD_SWEEP));
    assert_eq!(drain_notified(&signals).await, MAX_YIELD_SWEEP);
    assert!(!sweep_yield(&view, &table, MAX_YIELD_SWEEP));
    assert_eq!(drain_notified(&signals).await, MAX_YIELD_SWEEP);
    assert!(sweep_yield(&view, &table, MAX_YIELD_SWEEP));
    assert_eq!(drain_notified(&signals).await, 1);

    table.begin_sweep_round();
    assert!(!sweep_yield(&view, &table, MAX_YIELD_SWEEP));
    assert_eq!(drain_notified(&signals).await, MAX_YIELD_SWEEP);
}

struct Silent;

impl MailboxHandler for Silent {
    fn on_tell(&self, _envelope: Envelope) {}
    fn on_ask(
        &self,
        _envelope: Envelope,
    ) -> Pin<Box<dyn std::future::Future<Output = Result<bytes::Bytes, AskHandlerError>> + Send>>
    {
        Box::pin(async {
            Err(AskHandlerError::from(bytes::Bytes::from_static(
                b"unavailable",
            )))
        })
    }
}

/// 租约失效期间别的进程已经可以接管，本机必须停用全部实体——即使视图仍然
/// degraded。少数派分区、quorum 不成立、accepting 翻假都会让进程长期 degraded，
/// 回收排在 degraded 早退之后等于「双登录直到分区恢复」。
#[tokio::test(start_paused = true)]
async fn a_lease_lapse_tears_down_every_entity_even_while_the_view_is_degraded() {
    // 没有 set_resident_hosting 的 local_only fabric 候选集为空，resident_hosts
    // 恒 degraded：这正是少数派分区与 accepting 翻假在本机看到的形状。
    let fabric = FabricHandle::local_only(Arc::new(Silent)).await;
    let table = ResidentTable::new(16, 4_096);
    let signals: Vec<Arc<Notify>> = (0..3).map(|index| install(&table, index)).collect();
    let placement = PlacementState::clustered(fabric.local_id(), Instant::now());
    let settings = ResidentSettings {
        placement_lease_duration: Duration::from_millis(200),
        ..ResidentSettings::default()
    };
    placement.refresh_lease(Instant::now(), settings.placement_lease_duration);

    tokio::time::advance(Duration::from_millis(300)).await;
    let now = Instant::now();
    assert!(placement.lease_lapsed(now));
    let outcome = tick(&fabric, &placement, &table, &settings, now, false);

    assert!(outcome.degraded);
    assert_eq!(placement.metrics().snapshot().lease_teardown_total, 1);
    for (index, signal) in signals.iter().enumerate() {
        assert!(was_notified(signal).await, "slot {index} 没有被要求让出");
    }
    // 续约仍然只发生在视图健康时：degraded 期间租约必须保持失效。
    assert!(placement.lease_lapsed(Instant::now()));
}

/// `kxed_placement_takeover_settled` 与接管门控同锚点：首次续约后满一个接管跨度才为 1，degraded 或租约失效即回到 0。
#[tokio::test(start_paused = true)]
async fn takeover_settled_follows_the_claim_anchor() {
    let local = NodeId(1);
    let placement = PlacementState::clustered(local, Instant::now()).single_process(false);
    let settings = ResidentSettings::default();
    let settled = || placement.metrics().snapshot().takeover_settled;
    placement.refresh_lease(Instant::now(), settings.placement_lease_duration);
    publish_takeover_settled(&placement, &settings, Instant::now(), true);
    assert!(!settled());

    tokio::time::advance(claim_span(&settings) - Duration::from_millis(1)).await;
    publish_takeover_settled(&placement, &settings, Instant::now(), true);
    assert!(!settled());
    tokio::time::advance(Duration::from_millis(1)).await;
    publish_takeover_settled(&placement, &settings, Instant::now(), true);
    assert!(settled());
    publish_takeover_settled(&placement, &settings, Instant::now(), false);
    assert!(!settled());

    let single = PlacementState::clustered(local, Instant::now()).single_process(true);
    publish_takeover_settled(&single, &settings, Instant::now(), false);
    assert!(single.metrics().snapshot().takeover_settled);

    let caller = PlacementState::clustered(local, Instant::now()).single_process(false);
    let caller_settings = ResidentSettings {
        hosting_enabled: false,
        ..ResidentSettings::default()
    };
    publish_takeover_settled(&caller, &caller_settings, Instant::now(), false);
    assert!(caller.metrics().snapshot().takeover_settled);
}

/// Fabric 停止后 membership 接收端每次都立即返回 Err，重算必须退回定时器节奏：
/// 一个窗口内的唤醒次数以 `window / sleep_for` 为上界，不能空转。
#[tokio::test]
async fn a_stopped_fabric_does_not_spin_the_watch_loop() {
    let fabric = FabricHandle::local_only(Arc::new(Silent)).await;
    fabric.shutdown().await;
    let (_signal, stop) = PluginStopSignal::new();
    let mut epoch_rx = Some(fabric.subscribe_membership());
    let sleep_for = Duration::from_millis(10);
    let window = Duration::from_millis(100);
    let started = Instant::now();
    let mut wakes = 0_u32;
    while started.elapsed() < window {
        assert!(wait_next(&mut epoch_rx, sleep_for, &stop).await);
        wakes += 1;
        assert!(
            wakes <= 12,
            "Fabric 关闭后 watch loop 在空转：{wakes} 次唤醒"
        );
    }
    assert!(epoch_rx.is_none(), "关闭的 membership 接收端必须被丢弃");
}
