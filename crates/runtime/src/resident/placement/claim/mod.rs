//! 接管门控：冷激活落表前验证前任已释放归属。法定人数一致性保证健康节点基于同一视图计算 HRW，门控负责覆盖 `lease_duration` 内的视图切换窗口。
//! `route()` 保持非阻塞：[`can_skip_probe`] 满足时零 RTT 直接激活，否则转入后台 [`run_handshake`] 异步完成前任探测与静默等待。

mod ask;
mod backoff;
mod safety;

pub(in crate::resident::placement) use safety::quiet_until;

use super::{ClaimOutcome, PlacementState, PlacementView};
use crate::fabric::{FabricHandle, NodeId, PLACEMENT_PROBE_TTL};
use crate::resident::fence::FenceSource;
use crate::resident::settings::ResidentSettings;
use crate::resident::table::{ClaimStamp, ResidentKey, ResidentTable};
use ask::{ask_release, ReleaseAskOutcome};
use backoff::{
    back_off, backoff_ceiling, backoff_entropy, handshake_backoff, last_probe_at, sleep_bounded,
    RETRY_BACKOFF,
};
use futures_util::StreamExt;
use safety::wait_quiet;
use std::sync::Arc;
use std::time::Duration;
use tokio::time::Instant;

/// 未获取前任 fence 高水位的放行路径（免握手跳过与 `lease_wait`）必须跨过至少 1 整秒以推进 fence 高 32 位秒基数。
const FENCE_SECOND: Duration = Duration::from_secs(1);

/// 进程就绪或租约恢复后的最短静默时长，同时作为 `Cleared` 缓存条目的有效期。
pub(crate) fn takeover_window(settings: &ResidentSettings) -> Duration {
    (settings.placement_lease_duration + settings.placement_claim_grace).max(FENCE_SECOND)
}

/// 健康视图确认某前任离开候选集后其仍可能持有归属的时长上界：`no_handshake_floor` 加最后一次续期的 `placement_lease_duration`。
pub(crate) fn departed_hold(settings: &ResidentSettings) -> Duration {
    no_handshake_floor(settings) + settings.placement_lease_duration
}

/// 接管占位的过期时间与单轮握手总时限，覆盖失联前任的 `departed_hold` 与正常 `takeover_window`。
pub(crate) fn claim_span(settings: &ResidentSettings) -> Duration {
    takeover_window(settings).max(departed_hold(settings))
}

/// 免握手直接激活所需的最短视图稳定下界：`PLACEMENT_PROBE_TTL`、单次 `placement_lease_renew_interval` 与 [`FENCE_SECOND`] 之和。
fn no_handshake_floor(settings: &ResidentSettings) -> Duration {
    PLACEMENT_PROBE_TTL + settings.placement_lease_renew_interval + FENCE_SECOND
}

/// 当前配置下的 `takeover_window` 是否足以覆盖 [`no_handshake_floor`] 以启用稳态免握手跳过。
pub(crate) fn skip_enabled(settings: &ResidentSettings) -> bool {
    takeover_window(settings) >= no_handshake_floor(settings)
}

fn stamp_of(placement: &PlacementState) -> ClaimStamp {
    ClaimStamp {
        epoch: placement.view().epoch(),
        lease_generation: placement.lease_generation(),
    }
}

/// 判定当前冷激活是否可跳过前任探测：单进程模式直接放行；集群模式下要求配置满足 [`skip_enabled`] 且自安全锚点起已稳定满一个 [`claim_span`]。
pub(crate) fn can_skip_probe(
    placement: &PlacementState,
    settings: &ResidentSettings,
    now: Instant,
) -> bool {
    if placement.is_single_process() {
        placement.metrics().record_claim(ClaimOutcome::Skipped);
        return true;
    }
    if !skip_enabled(settings) {
        return false;
    }
    let view = placement.view();
    let stable_since = view.since().max(placement.ready_at());
    let Some(anchor) = view.overflow_anchor(stable_since) else {
        return false;
    };
    let stable_enough = now >= anchor + claim_span(settings);
    if stable_enough {
        placement.metrics().record_claim(ClaimOutcome::Skipped);
    }
    stable_enough
}

/// 计算待探测的前任节点集合：当前候选集（除本机）、`since` 以来离开的节点及被静默排除的成员并集。
fn predecessors(view: &PlacementView, local: NodeId, since: Instant) -> Vec<NodeId> {
    let mut found: Vec<NodeId> = view
        .nodes()
        .iter()
        .copied()
        .filter(|&node| node != local)
        .collect();
    for node in view
        .recently_left(since)
        .chain(view.excluded().iter().copied())
    {
        if node != local && !found.contains(&node) {
            found.push(node);
        }
    }
    found
}

/// 返回失联前任必然已停止发放归属的安全时刻；前任仍在候选集内或离开尚未被健康视图确认时返回 `None`。
fn lease_wait_until(
    view: &PlacementView,
    predecessor: NodeId,
    settings: &ResidentSettings,
) -> Option<Instant> {
    let excluded = !view.is_degraded() && view.excluded().contains(&predecessor);
    view.left_at(predecessor)
        .or_else(|| excluded.then(|| view.since()))
        .map(|confirmed| confirmed + departed_hold(settings))
}

/// 单轮后台接管握手的目标描述与递增轮次号。
pub(crate) struct ClaimRound {
    pub(crate) key: ResidentKey,
    pub(crate) digest: [u8; 16],
    pub(crate) round: u64,
}

/// 并发向全部前任发起释放探测并等待静默锚点到期，视图与租约代次全程未变时将目标标记为 `Cleared`。
pub(crate) async fn run_handshake(
    fabric: FabricHandle,
    placement: Arc<PlacementState>,
    table: Arc<ResidentTable>,
    fence: Arc<FenceSource>,
    claim: ClaimRound,
    settings: ResidentSettings,
) {
    let (key, round) = (&claim.key, claim.round);
    let view = placement.view();
    let local = view.local();
    let stamp = ClaimStamp {
        epoch: view.epoch(),
        lease_generation: placement.lease_generation(),
    };
    let now = Instant::now();
    let window = takeover_window(&settings);
    let hold = departed_hold(&settings);
    let targets = predecessors(&view, local, now.checked_sub(hold).unwrap_or(now));
    let deadline = now + claim_span(&settings);
    let cleared = resolve_all(
        targets,
        settings.placement_claim_concurrency,
        |predecessor| {
            resolve_predecessor(
                &fabric,
                &placement,
                &fence,
                &claim,
                predecessor,
                deadline,
                &settings,
            )
        },
    )
    .await;
    if !cleared {
        placement.metrics().record_claim(ClaimOutcome::Timeout);
        table.claim_abandon(key, round);
        return;
    }
    if !wait_quiet(&placement, stamp, claim_span(&settings)).await {
        placement.metrics().record_claim(ClaimOutcome::Stale);
        table.claim_abandon(key, round);
        return;
    }
    table.claim_mark_cleared(key, round, stamp, Instant::now() + window);
}

/// 以 `limit` 为在途并发上限解析全部前任节点，任一前任失败时立即短路返回 `false`。
async fn resolve_all<F>(targets: Vec<NodeId>, limit: usize, resolve: impl Fn(NodeId) -> F) -> bool
where
    F: std::future::Future<Output = bool>,
{
    futures_util::stream::iter(targets.into_iter().map(resolve))
        .buffer_unordered(limit.max(1))
        .all(|cleared| async move { cleared })
        .await
}

/// 解析单个前任的释放状态：存活前任返回 `Retained`/`Busy` 或背压时退避重试；仅当传输层确认未送达且该前任已被健康视图确认离开时，才等待至其租约持有期结束。
async fn resolve_predecessor(
    fabric: &FabricHandle,
    placement: &Arc<PlacementState>,
    fence: &FenceSource,
    claim: &ClaimRound,
    predecessor: NodeId,
    deadline: Instant,
    settings: &ResidentSettings,
) -> bool {
    let entropy = backoff_entropy(claim, predecessor);
    let ceiling = backoff_ceiling(settings);
    let last_probe = last_probe_at(
        deadline,
        settings.placement_release_timeout,
        ceiling,
        entropy,
    );
    let mut attempt = 0u32;
    loop {
        let now = Instant::now();
        if now >= deadline {
            return false;
        }
        let remaining = deadline
            .saturating_duration_since(now)
            .min(settings.call_timeout);
        match ask_release(fabric, fence, predecessor, &claim.key, remaining).await {
            ReleaseAskOutcome::Cleared(outcome) => {
                placement.metrics().record_claim(outcome);
                return true;
            }
            ReleaseAskOutcome::Retry => {
                placement.metrics().record_claim(ClaimOutcome::Retained);
                back_off(
                    deadline,
                    last_probe,
                    handshake_backoff(entropy, attempt, ceiling),
                )
                .await;
                attempt = attempt.saturating_add(1);
            }
            ReleaseAskOutcome::Backpressure => {
                placement.metrics().record_claim(ClaimOutcome::Backpressure);
                back_off(
                    deadline,
                    last_probe,
                    handshake_backoff(entropy, attempt, ceiling),
                )
                .await;
                attempt = attempt.saturating_add(1);
            }
            ReleaseAskOutcome::Uncertain => return false,
            ReleaseAskOutcome::Unreachable => {
                let Some(safe_at) = lease_wait_until(&placement.view(), predecessor, settings)
                else {
                    sleep_bounded(deadline, RETRY_BACKOFF).await;
                    continue;
                };
                if Instant::now() >= safe_at {
                    placement.metrics().record_claim(ClaimOutcome::LeaseWait);
                    return true;
                }
                sleep_bounded(deadline, safe_at.saturating_duration_since(Instant::now())).await;
            }
        }
    }
}

#[cfg(test)]
mod tests;
