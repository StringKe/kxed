//! 接管门控：`Absent -> Claiming` 必须过的唯一闸门。视图一致性 quorum 保证非 degraded 节点在同一份视图上算 HRW，
//! 门控只需覆盖租约 TTL 内的视图切换窗口。`route()` 同步非阻塞：[`can_skip_probe`] 命中时零 RTT 直接激活，
//! 未命中时门控转入后台 [`run_handshake`] 独立推进。

use super::{ClaimOutcome, PlacementState, PlacementView};
use crate::fence::FenceSource;
use crate::settings::ResidentSettings;
use crate::table::{ClaimStamp, ResidentKey, ResidentTable};
use crate::wire::{self, ResidentReleaseFrame, ResidentReleaseOutcome, ResidentReleaseReply};
use kxed_fabric::{AskErr, Dest, FabricHandle, NodeId, KIND_RESIDENT_RELEASE};
use std::sync::Arc;
use std::time::Duration;
use tokio::time::Instant;

/// 单个前任 ask 之间的退避；只影响重试节奏，不影响正确性——正确性完全
/// 来自「绝不把未明确清除的前任当成已清除」。
const RETRY_BACKOFF: Duration = Duration::from_millis(120);

/// fence 的高 32 位是激活时刻的 unix 秒。凡是拿不到前任 fence 高水位就放行的
/// 路径（零 RTT 跳过、`lease_wait`），必须等满一整秒才能保证接管方的激活秒严格
/// 大于前任的激活秒，否则同一秒内接管会发出比前任更小的 fence。
const FENCE_SECOND: Duration = Duration::from_secs(1);

/// 一个前任的租约在它离开视图之后最多还能存活多久；也是本进程启动后
/// 「看不见的前任」可能仍持有 key 的静默期。下界 [`FENCE_SECOND`] 见其说明。
pub(crate) fn takeover_window(settings: &ResidentSettings) -> Duration {
    (settings.placement_lease_ttl + settings.placement_claim_grace).max(FENCE_SECOND)
}

/// 当前放置代次；`Cleared` 结论只在同一份 `(epoch, lease_generation)` 下有效。
fn stamp_of(placement: &PlacementState) -> ClaimStamp {
    ClaimStamp {
        epoch: placement.view().epoch(),
        lease_generation: placement.lease_generation(),
    }
}

/// 步骤 1：是否可以跳过探测直接激活。只有两种情况：`fabric.seeds` 为空的单进程部署按定义没有前任；
/// 或者视图与本进程都已稳定超过一个 takeover window，任何前任的租约必然已经过期。
/// 「当前视图只有本机」不是理由：刚 join、gossip 尚未收敛的进程也只看得见自己。
pub(crate) fn can_skip_probe(
    placement: &PlacementState,
    settings: &ResidentSettings,
    now: Instant,
) -> bool {
    let view = placement.view();
    let stable_since = view.since().max(placement.ready_at());
    let stable_enough = now >= stable_since + takeover_window(settings);
    let skip = placement.is_single_process() || stable_enough;
    if skip {
        placement.metrics().record_claim(ClaimOutcome::Skipped);
    }
    skip
}

/// 步骤 2：前任全集 = 当前候选集去掉本机，并上一个 takeover window 内离开的节点。
/// 不按 HRW 排名裁剪：join 之前的视图不含本机，任何成员都可能是那份视图的赢家。
fn predecessors(view: &PlacementView, local: NodeId, since: Instant) -> Vec<NodeId> {
    let mut found: Vec<NodeId> = view
        .nodes()
        .iter()
        .copied()
        .filter(|&node| node != local)
        .collect();
    for node in view.recently_left(since) {
        if node != local && !found.contains(&node) {
            found.push(node);
        }
    }
    found
}

/// 后台握手任务体：并发解析每一个前任；全部清除后再等到本进程静默满一个 takeover window
/// （覆盖启动前就已离开、本进程从未见过的前任），且放置代次未变，才把 `key` 标记为该代次下 `Cleared`。
/// 任何一步失败都放弃这次门控，`route()` 的下一次冷激活重新发起。
pub(crate) async fn run_handshake(
    fabric: FabricHandle,
    placement: Arc<PlacementState>,
    table: Arc<ResidentTable>,
    fence: Arc<FenceSource>,
    key: ResidentKey,
    settings: ResidentSettings,
) {
    let view = placement.view();
    let local = view.local();
    let stamp = stamp_of(&placement);
    let now = Instant::now();
    let window = takeover_window(&settings);
    let targets = predecessors(&view, local, now.checked_sub(window).unwrap_or(now));
    let deadline = now + window;
    let resolutions = futures_util::future::join_all(targets.into_iter().map(|predecessor| {
        resolve_predecessor(
            &fabric,
            &placement,
            &fence,
            &key,
            predecessor,
            deadline,
            &settings,
        )
    }))
    .await;
    if !resolutions.into_iter().all(|cleared| cleared) {
        placement.metrics().record_claim(ClaimOutcome::Timeout);
        table.claim_abandon(&key);
        return;
    }
    if !wait_quiet(&placement, stamp, window).await {
        placement.metrics().record_claim(ClaimOutcome::Stale);
        table.claim_abandon(&key);
        return;
    }
    table.claim_mark_cleared(&key, stamp, Instant::now() + window);
}

/// 等到「本进程连续静默满一个 takeover window」。锚点 `ready_at()` 会在等待期间
/// 因为租约失效恢复被推后，所以每次醒来都要重新求值；代次一变就说明这次门控的
/// 前提已经作废，返回 false 让调用方放弃。
async fn wait_quiet(placement: &PlacementState, stamp: ClaimStamp, window: Duration) -> bool {
    loop {
        if stamp_of(placement) != stamp {
            return false;
        }
        let target = placement.ready_at() + window;
        if Instant::now() >= target {
            return true;
        }
        tokio::time::sleep_until(target).await;
    }
}

/// 单个前任的释放解析：明确回复直接决定结局；只有传输层错误（联系不上）
/// 才允许退化成「等待对方租约必然过期」，且仅当我们知道它何时离开视图
/// （`left_at` 非空）——否则只能反复重试同一个 ask（设计 §5.2 表格）。
async fn resolve_predecessor(
    fabric: &FabricHandle,
    placement: &Arc<PlacementState>,
    fence: &FenceSource,
    key: &ResidentKey,
    predecessor: NodeId,
    deadline: Instant,
    settings: &ResidentSettings,
) -> bool {
    loop {
        let now = Instant::now();
        if now >= deadline {
            return false;
        }
        let remaining = deadline
            .saturating_duration_since(now)
            .min(settings.placement_release_timeout);
        match ask_release(fabric, fence, predecessor, key, remaining).await {
            ReleaseAskOutcome::Cleared(outcome) => {
                placement.metrics().record_claim(outcome);
                return true;
            }
            // 对方明确回复仍是 owner 或正在排空：它是活的，只能退避重
            // 试，绝不允许退化到「等租约过期」——那条快路径专属于「联系
            // 不上」的场景，混用会把有界双写变成无界双写。
            ReleaseAskOutcome::Retry => {
                placement.metrics().record_claim(ClaimOutcome::Retained);
                sleep_bounded(deadline, RETRY_BACKOFF).await;
            }
            ReleaseAskOutcome::Unreachable => {
                let Some(left_at) = placement.view().left_at(predecessor) else {
                    // 它还在视图里，只能重试同一个 ask，不能假装它租约会
                    // 过期。
                    sleep_bounded(deadline, RETRY_BACKOFF).await;
                    continue;
                };
                let safe_at =
                    left_at + settings.placement_lease_ttl + settings.placement_claim_grace;
                if Instant::now() >= safe_at {
                    placement.metrics().record_claim(ClaimOutcome::LeaseWait);
                    return true;
                }
                sleep_bounded(deadline, safe_at.saturating_duration_since(Instant::now())).await;
            }
        }
    }
}

async fn sleep_bounded(deadline: Instant, wanted: Duration) {
    let bounded = wanted.min(deadline.saturating_duration_since(Instant::now()));
    if !bounded.is_zero() {
        tokio::time::sleep(bounded).await;
    }
}

enum ReleaseAskOutcome {
    Cleared(ClaimOutcome),
    Retry,
    Unreachable,
}

async fn ask_release(
    fabric: &FabricHandle,
    fence: &FenceSource,
    predecessor: NodeId,
    key: &ResidentKey,
    deadline: Duration,
) -> ReleaseAskOutcome {
    let frame = ResidentReleaseFrame {
        kind: key.kind,
        id: key.id.clone(),
    };
    let Ok(payload) = wire::encode_bounded(&frame, wire::MAX_PAYLOAD) else {
        return ReleaseAskOutcome::Unreachable;
    };
    match fabric
        .ask(
            Dest::Node(predecessor),
            KIND_RESIDENT_RELEASE,
            payload,
            deadline,
        )
        .await
    {
        Ok(bytes) => match wire::decode_bounded::<ResidentReleaseReply>(&bytes) {
            Ok(reply) => {
                // 无论结局如何都吸收前任的 fence 高水位：本机后续发放的 fence
                // 必须大于它，否则同一秒内接管会让业务的乐观锁拒绝新 owner。
                fence.observe(reply.fence);
                match reply.outcome {
                    ResidentReleaseOutcome::Released => {
                        ReleaseAskOutcome::Cleared(ClaimOutcome::Released)
                    }
                    ResidentReleaseOutcome::Absent => {
                        ReleaseAskOutcome::Cleared(ClaimOutcome::Absent)
                    }
                    ResidentReleaseOutcome::Retained | ResidentReleaseOutcome::Busy => {
                        ReleaseAskOutcome::Retry
                    }
                }
            }
            Err(_) => ReleaseAskOutcome::Unreachable,
        },
        // `Overloaded`/`Closed`/`TooLarge`/`Handler(_)` 没有专属分支：它们
        // 与设计表格里点名的四个变体一样，都不能证明对方已经放弃所有权，
        // 一律并入保守的「联系不上」桶。
        Err(AskErr::PeerDead | AskErr::Timeout | AskErr::NoRoute | AskErr::Busy) => {
            ReleaseAskOutcome::Unreachable
        }
        Err(_) => ReleaseAskOutcome::Unreachable,
    }
}

#[cfg(test)]
mod tests;
