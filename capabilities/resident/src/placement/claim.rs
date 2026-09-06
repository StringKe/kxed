//! 接管门控：`Absent -> Claiming` 必须过的唯一闸门。视图一致性 quorum 保证非 degraded 节点在同一份视图上算 HRW，
//! 门控只需覆盖租约 TTL 内的视图切换窗口。`route()` 同步非阻塞：[`can_skip_probe`] 命中时零 RTT 直接激活，
//! 未命中时门控转入后台 [`run_handshake`] 独立推进。

use super::{ClaimOutcome, PlacementState, PlacementView};
use crate::fence::FenceSource;
use crate::settings::ResidentSettings;
use crate::table::{ClaimStamp, ResidentKey, ResidentTable};
use crate::wire::{self, ResidentReleaseFrame, ResidentReleaseOutcome, ResidentReleaseReply};
use futures_util::StreamExt;
use kxed_fabric::{
    AskErr, Dest, FabricHandle, NodeId, KIND_RESIDENT_RELEASE, PLACEMENT_PROBE_INTERVAL,
    PLACEMENT_PROBE_TTL,
};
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

/// 不经握手直接激活所需的最短稳定时长。一个 gossip 滞后但仍存活的前任最迟在「最后一次探针 + `PLACEMENT_PROBE_TTL`」
/// 才被打成 degraded，那次探针本身能晚到一个 `PLACEMENT_PROBE_INTERVAL`，degraded 还要等下一次 lease tick 才发布进视图，
/// 而 `locate_new` 读的是已发布视图；末尾的 [`FENCE_SECOND`] 保证两边的冷激活不共用同一个 fence 秒基数。
fn no_handshake_floor(settings: &ResidentSettings) -> Duration {
    PLACEMENT_PROBE_TTL + PLACEMENT_PROBE_INTERVAL + settings.placement_lease_tick + FENCE_SECOND
}

/// 当前放置代次；`Cleared` 结论只在同一份 `(epoch, lease_generation)` 下有效。
fn stamp_of(placement: &PlacementState) -> ClaimStamp {
    ClaimStamp {
        epoch: placement.view().epoch(),
        lease_generation: placement.lease_generation(),
    }
}

/// 步骤 1：是否可以跳过探测直接激活。只有两种情况：`fabric.seeds` 为空的单进程部署按定义没有前任；
/// 或者视图与本进程都已稳定超过 [`no_handshake_floor`]，任何前任都必然已经停止发放归属。
/// 「当前视图只有本机」不是理由：刚 join、gossip 尚未收敛的进程也只看得见自己。
pub(crate) fn can_skip_probe(
    placement: &PlacementState,
    settings: &ResidentSettings,
    now: Instant,
) -> bool {
    if placement.is_single_process() {
        placement.metrics().record_claim(ClaimOutcome::Skipped);
        return true;
    }
    let window = takeover_window(settings);
    // 窗口盖不住这条下界时一律走握手：滞后前任的冷激活与本机的跳过激活会落在同一墙钟秒，两边 `fence.next()` 的秒基数相等，存储 CAS 分不出先后。
    if window < no_handshake_floor(settings) {
        return false;
    }
    let view = placement.view();
    let stable_since = view.since().max(placement.ready_at());
    let stable_enough = now >= stable_since + window;
    if stable_enough {
        placement.metrics().record_claim(ClaimOutcome::Skipped);
    }
    stable_enough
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
    round: u64,
) {
    let view = placement.view();
    let local = view.local();
    let stamp = stamp_of(&placement);
    let now = Instant::now();
    let window = takeover_window(&settings);
    let targets = predecessors(&view, local, now.checked_sub(window).unwrap_or(now));
    let deadline = now + window;
    let cleared = resolve_all(
        targets,
        settings.placement_claim_concurrency,
        |predecessor| {
            resolve_predecessor(
                &fabric,
                &placement,
                &fence,
                &key,
                predecessor,
                deadline,
                &settings,
            )
        },
    )
    .await;
    if !cleared {
        placement.metrics().record_claim(ClaimOutcome::Timeout);
        table.claim_abandon(&key, round);
        return;
    }
    if !wait_quiet(&placement, stamp, window).await {
        placement.metrics().record_claim(ClaimOutcome::Stale);
        table.claim_abandon(&key, round);
        return;
    }
    table.claim_mark_cleared(&key, round, stamp, Instant::now() + window);
}

/// 有上限的并发解析：任意时刻在途的前任探测不超过 `limit`。一次再平衡会让大
/// 量 key 同时冷激活，每个 key 又向全部前任扇出，无上限并发直接打爆对端的
/// peer credit，握手因此集体退化成背压。任一前任未清除即短路。
async fn resolve_all<F>(targets: Vec<NodeId>, limit: usize, resolve: impl Fn(NodeId) -> F) -> bool
where
    F: std::future::Future<Output = bool>,
{
    futures_util::stream::iter(targets.into_iter().map(resolve))
        .buffer_unordered(limit.max(1))
        .all(|cleared| async move { cleared })
        .await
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
    let mut attempt = 0u32;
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
            // 背压既不是「前任仍持有 key」也不是「前任已清干净」的证据：对端
            // 过载而已，退避重试同一个前任是安全且必要的。
            ReleaseAskOutcome::Backpressure => {
                placement.metrics().record_claim(ClaimOutcome::Backpressure);
                sleep_bounded(deadline, backpressure_backoff(predecessor, attempt)).await;
                attempt = attempt.saturating_add(1);
            }
            // 对端可能已经执行过这次释放，也可能根本没收到：两种都不能证明它
            // 清干净了，重试也换不来更强的结论，直接判未清除。
            ReleaseAskOutcome::Uncertain => return false,
            ReleaseAskOutcome::Unreachable => {
                let Some(left_at) = placement.view().left_at(predecessor) else {
                    // 它还在视图里，只能重试同一个 ask，不能假装它租约会
                    // 过期。
                    sleep_bounded(deadline, RETRY_BACKOFF).await;
                    continue;
                };
                // 与零 RTT 跳过共用同一个带 `FENCE_SECOND` 下限的窗口：这条路
                // 径同样拿不到前任的 fence 高水位，不等满一整秒接管方发出的
                // fence 会小于等于前任的，业务的乐观锁反而判前任赢。
                let safe_at = left_at + takeover_window(settings);
                if Instant::now() >= safe_at {
                    placement.metrics().record_claim(ClaimOutcome::LeaseWait);
                    return true;
                }
                sleep_bounded(deadline, safe_at.saturating_duration_since(Instant::now())).await;
            }
        }
    }
}

/// 背压退避的指数增长与抖动。熵源取前任 `NodeId` 的低位而不是 `rand`：同一批
/// 被同一次再平衡唤醒的握手必须错开，但错开方式要可复现，否则「这次接管为什么
/// 慢」在事后无从解释。
fn backpressure_backoff(predecessor: NodeId, attempt: u32) -> Duration {
    let base = RETRY_BACKOFF.saturating_mul(1u32 << attempt.min(5));
    let mix = (predecessor.0 as u64).rotate_left(attempt % 64) ^ u64::from(attempt);
    let nanos = u64::try_from(base.as_nanos()).unwrap_or(u64::MAX);
    Duration::from_nanos(nanos.saturating_mul(50 + (mix % 51)) / 100)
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
    /// 对端过载（`AskErr::is_backpressure`）：退避后重试同一个前任。
    Backpressure,
    /// 请求确定没到对端 handler（`is_never_delivered`）：重发安全。
    Unreachable,
    /// 对端 handler 可能已经执行（`may_have_executed`）：不重试，判未清除。
    Uncertain,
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
            // 应答解不开与联系不上同样不能证明对方放弃了所有权，但对端是活
            // 的，只能重试同一个 ask。
            Err(_) => ReleaseAskOutcome::Unreachable,
        },
        Err(error) => ask_failure(&error),
    }
}

/// 传输层失败到握手结论的映射。三条判据来自 Fabric 自己（`AskErr` 的分类是穷
/// 尽 match），这里不再抄一份变体表：抄一份就会在新增变体时静默漏判，把可能已
/// 执行的释放当成「没送到」重发。
fn ask_failure(error: &AskErr) -> ReleaseAskOutcome {
    if error.is_backpressure() {
        return ReleaseAskOutcome::Backpressure;
    }
    if error.is_never_delivered() {
        return ReleaseAskOutcome::Unreachable;
    }
    ReleaseAskOutcome::Uncertain
}

#[cfg(test)]
mod tests;
