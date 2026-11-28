//! 放置视图监听循环：合并消费成员变更通知与 `lease_renew_interval` 周期，驱动视图重算、有界差分让出与租约续期。

use super::claim::{claim_span, departed_hold, quiet_until};
use super::{PlacementState, PlacementView};
use crate::fabric::placement::hrw_winner;
use crate::fabric::FabricHandle;
use crate::resident::settings::ResidentSettings;
use crate::resident::table::ResidentTable;
use kxed_core::plugin::PluginStopToken;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::watch;
use tokio::time::Instant;

/// 单轮有界差分扫描检查的最大激活 slot 数量；未扫到的 slot 仍由热路径 `locate_existing` 与 `still_owner` 保证归属正确性。
const MAX_YIELD_SWEEP: usize = 256;

/// 视图降级或差分扫描未完成时的加速重试间隔上限，兼顾启动收敛与大实例数节点的让出速度。
const DEGRADED_RETICK: Duration = Duration::from_millis(25);

/// 单次扫描周期为调度抖动、HRW 重算与快照排序预留的余量。
const SWEEP_TICK_ALLOWANCE: Duration = Duration::from_millis(5);

/// 判定本机单调钟曾发生停滞的对端领先阈值，取租约有效期的一半。
fn clock_stall_limit(settings: &ResidentSettings) -> Duration {
    settings.placement_lease_duration / 2
}

/// 视图变更后健康前任节点通过差分扫描撤销任意本地 key 归属的耗时上界。
pub(crate) fn sweep_reach(settings: &ResidentSettings) -> Duration {
    let samples = settings.capacity_instances.div_ceil(MAX_YIELD_SWEEP) + 1;
    let period =
        settings.placement_lease_renew_interval.min(DEGRADED_RETICK) + SWEEP_TICK_ALLOWANCE;
    period.saturating_mul(u32::try_from(samples).unwrap_or(u32::MAX))
}

/// 持续运行放置监听循环直至收到 `stop` 取消信号。
pub(crate) async fn run(
    fabric: FabricHandle,
    placement: Arc<PlacementState>,
    table: Arc<ResidentTable>,
    settings: ResidentSettings,
    stop: PluginStopToken,
) {
    let lease_renew_interval = settings.placement_lease_renew_interval;
    let mut epoch_rx = Some(fabric.subscribe_membership());
    let mut sweep_pending = false;
    loop {
        let outcome = tick(
            &fabric,
            &placement,
            &table,
            &settings,
            Instant::now(),
            sweep_pending,
        );
        sweep_pending = outcome.sweep_pending;
        let sleep_for = if outcome.degraded || outcome.sweep_pending {
            lease_renew_interval.min(DEGRADED_RETICK)
        } else {
            lease_renew_interval
        };
        if !wait_next(&mut epoch_rx, sleep_for, &stop).await {
            return;
        }
    }
}

/// 等待下一次重算时机，`stop` 取消时返回 `false`；Fabric 关闭后丢弃已断开的成员订阅端以退回纯定时唤醒。
async fn wait_next(
    epoch_rx: &mut Option<watch::Receiver<u64>>,
    sleep_for: Duration,
    stop: &PluginStopToken,
) -> bool {
    let membership_closed = tokio::select! {
        changed = membership_changed(epoch_rx.as_mut()) => changed.is_err(),
        () = tokio::time::sleep(sleep_for) => false,
        () = stop.cancelled() => return false,
    };
    if membership_closed {
        *epoch_rx = None;
    }
    true
}

async fn membership_changed(
    epoch_rx: Option<&mut watch::Receiver<u64>>,
) -> Result<(), watch::error::RecvError> {
    match epoch_rx {
        Some(receiver) => receiver.changed().await,
        None => std::future::pending().await,
    }
}

struct TickOutcome {
    degraded: bool,
    sweep_pending: bool,
}

/// 执行单轮同步重算：构建并发布新视图、推进有界差分扫描、校验时钟停滞与租约状态，并在健康视图下续期租约。
fn tick(
    fabric: &FabricHandle,
    placement: &PlacementState,
    table: &ResidentTable,
    settings: &ResidentSettings,
    now: Instant,
    sweep_pending: bool,
) -> TickOutcome {
    if fabric.is_in_cluster() {
        placement.observe_cluster_peers();
    }
    table.claim_sweep(now);
    let hosts = fabric.resident_hosts();
    let degraded = hosts.is_degraded();
    placement.metrics().set_agreement(hosts.agreement());
    placement
        .metrics()
        .set_degraded_reason(hosts.degraded_reason());
    let candidates: Vec<(crate::fabric::NodeId, u64)> = hosts.as_slice().to_vec();
    let previous = *placement.view();
    // 放行跨度之外的离开记录已无需参与接管握手，可安全淘汰。
    let horizon = now.checked_sub(departed_hold(settings)).unwrap_or(now);
    let next = PlacementView::build(
        fabric.local_id(),
        &previous,
        &candidates,
        degraded,
        now,
        horizon,
    )
    .with_excluded(hosts.excluded());
    // 先发布新视图使先前的 `verified_epoch` 立即失效，再从上一轮游标位置继续有界差分扫描。
    let republished = next.epoch() != previous.epoch();
    if republished {
        table.begin_sweep_round();
    }
    let mut pending = sweep_pending || republished;
    let sweep_view = (pending && !next.is_degraded()).then_some(next);
    let next_degraded = next.is_degraded();
    placement.publish(next);
    if let Some(view) = sweep_view {
        pending = !sweep_yield(&view, table, MAX_YIELD_SWEEP);
    }
    if let Some(stalled) = fabric.take_peer_clock_lead(clock_stall_limit(settings)) {
        placement.revoke_lease();
        placement.metrics().record_clock_stall();
        tracing::warn!(
            stalled_ms = u64::try_from(stalled.as_millis()).unwrap_or(u64::MAX),
            "local monotonic clock stalled behind the peers; the placement lease is revoked"
        );
    }
    // 租约过期回收优先于降级早退，确保少数派分区期间已过期的本地实体及时停用并释放外部资源。
    if placement.lease_lapsed(now) && !teardown_after_lapse(placement, table) {
        publish_takeover_settled(placement, settings, now, false);
        return TickOutcome {
            degraded: true,
            sweep_pending: pending,
        };
    }
    if next_degraded {
        publish_takeover_settled(placement, settings, now, false);
        return TickOutcome {
            degraded: true,
            sweep_pending: pending,
        };
    }
    placement.refresh_lease(now, settings.placement_lease_duration);
    publish_takeover_settled(placement, settings, now, true);
    TickOutcome {
        degraded: false,
        sweep_pending: pending,
    }
}

/// 按与接管门控相同的计时锚点更新 `kxed_placement_takeover_settled`；不托管实体的客户端进程恒置为 `true`。
fn publish_takeover_settled(
    placement: &PlacementState,
    settings: &ResidentSettings,
    now: Instant,
    healthy: bool,
) {
    let quiet = || quiet_until(placement, claim_span(settings)).is_some_and(|at| now >= at);
    let settled =
        !settings.hosting_enabled || placement.is_single_process() || (healthy && quiet());
    placement.metrics().set_takeover_settled(settled);
}

/// 租约过期后先将全部本地激活实体标记为 `Relocated`，待 `active == 0` 后才允许重新续期租约。
fn teardown_after_lapse(placement: &PlacementState, table: &ResidentTable) -> bool {
    if table.active() == 0 {
        return true;
    }
    if !placement.begin_lease_teardown() {
        return false;
    }
    placement.metrics().record_lease_teardown();
    table.relocate_all();
    false
}

/// 在健康视图下抽样检查最多 `limit` 个激活 slot，向已失去本机归属的实例发出让出信号；返回本轮快照是否已全部扫完。
fn sweep_yield(view: &PlacementView, table: &ResidentTable, limit: usize) -> bool {
    let batch = table.sample_active(limit);
    for entry in &batch.entries {
        if hrw_winner(entry.key_digest, view.nodes()) != Some(view.local()) {
            entry.yield_ownership();
        }
    }
    batch.completed
}

#[cfg(test)]
mod tests;
