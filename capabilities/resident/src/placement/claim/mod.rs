//! 接管门控：`Absent -> Claiming` 必须过的唯一闸门。视图一致性 quorum 保证非 degraded 节点在同一份视图上算 HRW，
//! 门控只需覆盖租约 TTL 内的视图切换窗口。`route()` 同步非阻塞：[`can_skip_probe`] 命中时零 RTT 直接激活，
//! 未命中时门控转入后台 [`run_handshake`] 独立推进。

mod ask;

use super::{ClaimOutcome, PlacementState, PlacementView};
use crate::fence::FenceSource;
use crate::jitter;
use crate::settings::ResidentSettings;
use crate::table::{ClaimStamp, ResidentKey, ResidentTable};
use ask::{ask_release, ReleaseAskOutcome};
use futures_util::StreamExt;
use kxed_fabric::{FabricHandle, NodeId, PLACEMENT_PROBE_TTL};
use std::sync::Arc;
use std::time::Duration;
use tokio::time::Instant;

/// 单个前任 ask 之间的退避基数；只影响重试节奏，不影响正确性——正确性完全
/// 来自「绝不把未明确清除的前任当成已清除」。
const RETRY_BACKOFF: Duration = Duration::from_millis(120);

/// 握手退避的上限；前任让出之后至多再过这么久就有下一次探测。
const MAX_HANDSHAKE_BACKOFF: Duration = Duration::from_secs(1);

/// fence 的高 32 位是激活时刻的 unix 秒。凡是拿不到前任 fence 高水位就放行的
/// 路径（零 RTT 跳过、`lease_wait`），必须等满一整秒才能保证接管方的激活秒严格
/// 大于前任的激活秒，否则同一秒内接管会发出比前任更小的 fence。
const FENCE_SECOND: Duration = Duration::from_secs(1);

/// 进程就绪或租约恢复后至少静默的时长，也是 `Cleared` 结论的有效期。下界 [`FENCE_SECOND`] 见其说明。
pub(crate) fn takeover_window(settings: &ResidentSettings) -> Duration {
    (settings.placement_lease_duration + settings.placement_claim_grace).max(FENCE_SECOND)
}

/// 离开已确认视图的前任最多还能持有归属多久，从本机第一次在非 degraded 视图里确认它不在候选集起算：
/// quorum 相交保证它最迟再过 [`no_handshake_floor`] 失去 agreement，最后一次续约的租约还能存活一个 `placement_lease_duration`。
pub(crate) fn departed_hold(settings: &ResidentSettings) -> Duration {
    no_handshake_floor(settings) + settings.placement_lease_duration
}

/// 握手占位的 TTL 与单轮握手的时限：必须盖住联系不上的前任的放行点，否则第一轮必然超时。
pub(crate) fn claim_span(settings: &ResidentSettings) -> Duration {
    takeover_window(settings).max(departed_hold(settings))
}

/// 不经握手直接激活所需的最短稳定时长。探针新鲜度按前任自己的时钟回显记账，前任最迟在交集成员改换指纹后
/// `PLACEMENT_PROBE_TTL` 失去 agreement，degraded 还要等下一次 `placement_lease_renew_interval` 续约才发布进视图，而 `locate_new` 读的是
/// 已发布视图；末尾的 [`FENCE_SECOND`] 保证两边的冷激活不共用同一个 fence 秒基数。
fn no_handshake_floor(settings: &ResidentSettings) -> Duration {
    PLACEMENT_PROBE_TTL + settings.placement_lease_renew_interval + FENCE_SECOND
}

/// 视图稳定后是否允许不经握手激活。窗口盖不住 [`no_handshake_floor`] 时一律走握手：滞后前任的冷激活与本机的
/// 跳过激活会落在同一墙钟秒，两边 `fence.next()` 的秒基数相等，存储 CAS 分不出先后。
pub(crate) fn skip_enabled(settings: &ResidentSettings) -> bool {
    takeover_window(settings) >= no_handshake_floor(settings)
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
    if !skip_enabled(settings) {
        return false;
    }
    let view = placement.view();
    let stable_since = view.since().max(placement.ready_at());
    let stable_enough = now >= stable_since + claim_span(settings);
    if stable_enough {
        placement.metrics().record_claim(ClaimOutcome::Skipped);
    }
    stable_enough
}

/// 步骤 2：前任全集 = 当前候选集去掉本机，并上一个 [`departed_hold`] 内离开的节点，以及仍在 gossip 里、因静默被排除的成员。
/// 不按 HRW 排名裁剪：join 之前的视图不含本机，任何成员都可能是那份视图的赢家。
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

/// 联系不上的前任最早何时必然已停止发放归属；`None` 表示它仍在候选集里，只能重试。
/// 锚点是本机确认它离开的时刻（[`PlacementView::left_at`]），不是它从 gossip 消失的时刻：多数派判离有先后，
/// 先判离的进程 degraded 期间它仍能凭后判离者的探针续约。被排除成员的离开记录被挤掉时退回非 degraded 视图的时刻。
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

/// 一轮握手的对象。`round` 由 `claim_begin` 发放、表内单调递增，同时是退避熵里的逐轮序号。
pub(crate) struct ClaimRound {
    pub(crate) key: ResidentKey,
    pub(crate) digest: [u8; 16],
    pub(crate) round: u64,
}

/// 后台握手任务体：并发解析每一个前任；全部清除后再等 [`wait_quiet`]（覆盖启动前就已离开、
/// 本进程从未见过的前任），且放置代次未变，才把 `key` 标记为该代次下 `Cleared`。
/// 任何一步失败都放弃这次门控，`route()` 的下一次冷激活重新发起。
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
    let stamp = stamp_of(&placement);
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

/// 等到本进程首次（或租约恢复后首次）确认视图之后满 `span`，覆盖本进程从未见过的前任。锚点 `ready_at()` 会在等待期间
/// 因为租约失效恢复被推后，所以每次醒来都要重新求值；代次一变就说明这次门控的
/// 前提已经作废，返回 false 让调用方放弃。
async fn wait_quiet(placement: &PlacementState, stamp: ClaimStamp, span: Duration) -> bool {
    loop {
        if stamp_of(placement) != stamp {
            return false;
        }
        let target = placement.ready_at() + span;
        if Instant::now() >= target {
            return true;
        }
        tokio::time::sleep_until(target).await;
    }
}

/// 单个前任的释放解析：明确回复直接决定结局；只有传输层错误（联系不上）
/// 才允许退化成「等待对方租约必然过期」，且仅当我们知道它何时离开视图
/// （`left_at` 非空）——否则只能反复重试同一个 ask（docs/RESIDENT.md 第 6 节步骤 3 的表）。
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
        // 前任最多等满 `release_timeout` 才回 Busy；只有剩余接管跨度大于它时，这个回答才先于 ask 超时到达。
        let remaining = deadline
            .saturating_duration_since(now)
            .min(settings.call_timeout);
        match ask_release(fabric, fence, predecessor, &claim.key, remaining).await {
            ReleaseAskOutcome::Cleared(outcome) => {
                placement.metrics().record_claim(outcome);
                return true;
            }
            // 对方明确回复仍是 owner 或正在排空：它是活的，只能退避重
            // 试，绝不允许退化到「等租约过期」——那条快路径专属于「联系
            // 不上」的场景，混用会把有界双写变成无界双写。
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
            // 背压既不是「前任仍持有 key」也不是「前任已清干净」的证据：对端
            // 过载而已，退避重试同一个前任是安全且必要的。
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
            // 对端可能已经执行过这次释放，也可能根本没收到：两种都不能证明它
            // 清干净了，重试也换不来更强的结论，直接判未清除。
            ReleaseAskOutcome::Uncertain => return false,
            ReleaseAskOutcome::Unreachable => {
                let Some(safe_at) = lease_wait_until(&placement.view(), predecessor, settings)
                else {
                    // 它还在视图里，只能重试同一个 ask，不能假装它租约会
                    // 过期。
                    sleep_bounded(deadline, RETRY_BACKOFF).await;
                    continue;
                };
                // 与零 RTT 跳过共用同一个带 `FENCE_SECOND` 下限的窗口：这条路
                // 径同样拿不到前任的 fence 高水位，不等满一整秒接管方发出的
                // fence 会小于等于前任的，业务的乐观锁反而判前任赢。
                if Instant::now() >= safe_at {
                    placement.metrics().record_claim(ClaimOutcome::LeaseWait);
                    return true;
                }
                sleep_bounded(deadline, safe_at.saturating_duration_since(Instant::now())).await;
            }
        }
    }
}

/// 熵来自 key digest、前任与本轮握手序号：同一次再平衡唤醒的、指向同一前任的一批 key 因此错开重试。
fn backoff_entropy(claim: &ClaimRound, predecessor: NodeId) -> u64 {
    jitter::entropy(&claim.digest, claim.round ^ predecessor.0 as u64)
}

/// 接管跨度不短于 `PLACEMENT_PROBE_TTL + FENCE_SECOND`，合法配置下恒为 [`MAX_HANDSHAKE_BACKOFF`]。
fn backoff_ceiling(settings: &ResidentSettings) -> Duration {
    (claim_span(settings) / 4).min(MAX_HANDSHAKE_BACKOFF)
}

/// 前任活着却没清除（`Retained`、应答 `Busy`、传输背压）时的退避：指数增长加半程抖动，以 [`backoff_ceiling`] 为上限。
fn handshake_backoff(entropy: u64, attempt: u32, ceiling: Duration) -> Duration {
    let base = RETRY_BACKOFF
        .saturating_mul(1u32 << attempt.min(16))
        .min(ceiling);
    jitter::half_jitter(base, entropy, attempt)
}

/// 最后一次探测的时刻：`deadline - reserve` 再按退避熵提前 `ceiling` 的半程到全程，同批 key 的最后一次探测因此也错开。
fn last_probe_at(
    deadline: Instant,
    reserve: Duration,
    ceiling: Duration,
    entropy: u64,
) -> Option<Instant> {
    deadline
        .checked_sub(reserve)?
        .checked_sub(jitter::half_jitter(ceiling, entropy, 0))
}

/// 截到截止时刻的退避醒来就判超时，不再探测；所以会越过 `last_probe` 的退避改在那一刻醒来，
/// 最后一次探测留足 `release_timeout` 等前任停用完回答。
async fn back_off(deadline: Instant, last_probe: Option<Instant>, wanted: Duration) {
    let now = Instant::now();
    match last_probe {
        Some(last_probe) if now < last_probe && now + wanted > last_probe => {
            tokio::time::sleep_until(last_probe).await;
        }
        _ => sleep_bounded(deadline, wanted).await,
    }
}

async fn sleep_bounded(deadline: Instant, wanted: Duration) {
    let bounded = wanted.min(deadline.saturating_duration_since(Instant::now()));
    if !bounded.is_zero() {
        tokio::time::sleep(bounded).await;
    }
}

#[cfg(test)]
mod tests;
