//! 放置视图 watch loop：唯一消费 `subscribe_membership()` 的地方，把 epoch
//! 变化或 `lease_renew_interval` 超时都当作「重算一次」的信号，不消费具体 epoch
//! 值——连续变更被自然合并。N=1 无声明时不会 spawn；有声明时不发帧、不建 session。

use super::claim::{claim_span, departed_hold};
use super::{PlacementState, PlacementView};
use crate::settings::ResidentSettings;
use crate::table::ResidentTable;
use kxed_core::plugin::PluginStopToken;
use kxed_fabric::placement::hrw_winner;
use kxed_fabric::FabricHandle;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::watch;
use tokio::time::Instant;

/// 差分 pass 每轮最多检查这么多个已激活 slot（docs/RESIDENT.md 第 5.3 节的「有界」上限）。
/// 差分 pass 只做主动 deactivate 与资源回收，不承担安全性：`locate_new`/`locate_existing`
/// 与 `route()` 提交点的 `still_owner` 才是热路径的正确性闸门，跳过的 slot 会在下一次调用时被正确处理。
const MAX_YIELD_SWEEP: usize = 256;

/// degraded 期间两次 tick 之间的上限间隔：既覆盖启动期「视图还没算过第一
/// 次」，也覆盖候选集超过 `MAX_NODES` 之类需要尽快恢复的场景，两者都不应
/// 该等满一个正常心跳周期——正常心跳周期是给稳态设计的，不是给恢复设计的。
const DEGRADED_RETICK: Duration = Duration::from_millis(25);

/// 每个 sweep tick 在重试间隔之外的余量：调度抖动、HRW 重算与一轮开始时的快照排序。
const SWEEP_TICK_ALLOWANCE: Duration = Duration::from_millis(5);

/// 视图变化后健康前任的 sweep 最迟多久撤销到任意一个 key 的归属。
/// 一整圈至多 `ceil(capacity / MAX_YIELD_SWEEP)` 次采样，多算一次覆盖视图变化时正在进行的那个 tick。
pub(crate) fn sweep_reach(settings: &ResidentSettings) -> Duration {
    let samples = settings.capacity_instances.div_ceil(MAX_YIELD_SWEEP) + 1;
    let period =
        settings.placement_lease_renew_interval.min(DEGRADED_RETICK) + SWEEP_TICK_ALLOWANCE;
    period.saturating_mul(u32::try_from(samples).unwrap_or(u32::MAX))
}

/// 跑到 `stop` 被取消为止——`PluginManager` 的 Service-kind managed task 约
/// 定优雅停机要能感知取消信号，否则 `shutdown()` 只能等到超时强制 abort。
/// 这个 loop 不持有跨 await 的锁，取消发生在哪个 select 分支都是安全退出点。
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
        // degraded 与 sweep 未跑完时都缩短到 `min(lease_renew_interval, 25ms)`。租约刷新仍然只在非 degraded 时发生（见 tick()），
        // 这条只影响「多快重新尝试」，不影响准入判定的安全性论证；否则一个托管上万实体的节点要几十秒才能让出全部陈旧 slot。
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

/// 等到下一次重算的时机；`stop` 被取消时返回 false。Fabric 停止后 membership 发送端
/// 已被取走，`changed()` 每次都立即返回 Err，继续轮询它会让 tick 空转，因此丢掉接收端只等定时器。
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

/// 一次 tick 的结论：新视图是否 degraded，以及差分 sweep 是否还没轮完一圈。
struct TickOutcome {
    degraded: bool,
    sweep_pending: bool,
}

/// 单次重算：构建下一份视图、按需发布、按需做有界差分 sweep、刷新租约。全
/// 部同步执行，第一次 tick 在 loop 入口就会立刻完成，不依赖定时器触发。
fn tick(
    fabric: &FabricHandle,
    placement: &PlacementState,
    table: &ResidentTable,
    settings: &ResidentSettings,
    now: Instant,
    sweep_pending: bool,
) -> TickOutcome {
    // seeds 为空的进程也可能被对端当作 seed 主动 gossip 进来；`is_in_cluster()`
    // 一旦在 membership 投影里见过远端成员就永久成立，「没有前任」这条零 RTT
    // 短路随之作废，成员抖动也不会把它重新打开。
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
    let candidates: Vec<(kxed_fabric::NodeId, u64)> = hosts.as_slice().to_vec();
    let previous = *placement.view();
    // `left_at` 的淘汰起点：放行跨度之外的离开记录不再是握手目标，可以安全挤掉。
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
    // 先发布新视图：旧 `verified_epoch` 立即失效，差分 pass 没跑完时失去归属的 slot 也会在 `locate_existing()` 的 HRW 重算里被拒绝。
    // 新一轮从上一轮的位置接着转，频繁的视图变化不会让尾部 slot 饿死。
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
    // 回收排在 degraded 早退之前：少数派分区、quorum 不成立、accepting 翻假都
    // 会让进程长期 degraded，租约在此期间失效意味着别的进程已经可以接管，本机
    // 的实体必须停用，否则业务持有的外部连接一直不断。
    if placement.lease_lapsed(now) && !teardown_after_lapse(placement, table) {
        publish_takeover_settled(placement, settings, now, false);
        return TickOutcome {
            degraded: true,
            sweep_pending: pending,
        };
    }
    // 续约仍然只在视图健康时发生：冻结的进程与 degraded 的进程都必须走向
    // 「租约自然过期、admit 一律失败」。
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

/// 与 `claim::wait_quiet` 用同一个锚点和跨度。按 tick 采样，翻真至多比门控晚一个 tick，不会早于门控放行。
/// 不发布 `resident_hosting` 的进程永远不是 owner，没有冷激活要等，恒为 1。
fn publish_takeover_settled(
    placement: &PlacementState,
    settings: &ResidentSettings,
    now: Instant,
    healthy: bool,
) {
    let settled = !settings.hosting_enabled
        || placement.is_single_process()
        || (healthy && now >= placement.ready_at() + claim_span(settings));
    placement.metrics().set_takeover_settled(settled);
}

/// 租约失效期间别的进程可能已经接管本机的实体：残留的 actor 拿着过期的内存
/// 状态，一旦续约就会以「owner」身份继续服务，形成双 owner。因此先把全部实体
/// 标记 Relocated，等它们都停用完毕（`active == 0`）才允许续约。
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

/// 把不再归本机的已激活 slot 标记 relocate；degraded 时调用方不会走到这
/// 里（docs/RESIDENT.md 第 5.2 节：拒绝新 claim 与新的冷激活，但不主动杀死已有 resident）。
/// 返回值是「本轮是否已经覆盖全部 slot」，false 表示还要继续轮转。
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
