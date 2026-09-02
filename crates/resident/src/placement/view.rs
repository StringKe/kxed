//! 放置视图快照本身：候选集、epoch、degraded 与去抖历史。构建是纯函数，
//! 不依赖 `FabricHandle`，可以脱离网络直接单元测试；跨进程通信是
//! [`super::watch`] 与 [`super::claim`] 的事。

use kxed_fabric::{NodeId, MAX_NODES};
use tokio::time::Instant;

/// 接管门控（`claim.rs`）回看历史视图推导前任集合时用到的窗口大小。
const RECENT_DIGESTS: usize = 4;

/// 一次历史候选集快照（不含当前视图本身）：接管门控用它事后对任意 key 重
/// 算「那个时刻谁会赢」。空槽（`len == 0`）表示进程还没经历过这么多次视
/// 图变化，调用方必须过滤掉，不能当成一次「候选集为空」参与 HRW。
#[derive(Clone, Copy)]
struct RecentCandidates {
    nodes: [NodeId; MAX_NODES],
    len: usize,
}

impl RecentCandidates {
    fn empty(local: NodeId) -> Self {
        Self {
            nodes: [local; MAX_NODES],
            len: 0,
        }
    }

    fn as_slice(&self) -> &[NodeId] {
        &self.nodes[..self.len]
    }
}

/// 一次放置视图快照：候选集（含本机，按 NodeId 升序）、epoch、degraded 与去
/// 抖历史。全部字段只读，每次 membership 变化产出一份新快照，不原地修改。
#[derive(Clone, Copy)]
pub(crate) struct PlacementView {
    nodes: [NodeId; MAX_NODES],
    len: usize,
    local: NodeId,
    digest: u64,
    epoch: u64,
    degraded: bool,
    since: Instant,
    left_at: [Option<(NodeId, Instant)>; MAX_NODES],
    recent: [u64; RECENT_DIGESTS],
    recent_candidates: [RecentCandidates; RECENT_DIGESTS],
}

impl PlacementView {
    /// 进程刚启动、watch loop 还没跑过第一次 tick 时的占位视图；`degraded =
    /// true` 让 admit() 在候选集确认前一律拒绝新的冷激活，不会误判本机是唯
    /// 一 owner。
    pub(crate) fn bootstrap(local: NodeId, now: Instant) -> Self {
        Self {
            nodes: [local; MAX_NODES],
            len: 0,
            local,
            digest: 0,
            epoch: 0,
            degraded: true,
            since: now,
            left_at: [None; MAX_NODES],
            recent: [0; RECENT_DIGESTS],
            recent_candidates: [RecentCandidates::empty(local); RECENT_DIGESTS],
        }
    }

    /// 从最新候选集重算一份视图；本函数本身不依赖 `FabricHandle`，是纯函数,
    /// 可以脱离网络直接单元测试。只有 digest 或 degraded 变化时才推进 epoch、
    /// 记录 left_at、滚动 recent；否则原样带出旧的簿记字段，epoch 不变。
    pub(crate) fn build(
        local: NodeId,
        previous: &PlacementView,
        candidates: &[(NodeId, u64)],
        degraded: bool,
        now: Instant,
    ) -> Self {
        let digest = kxed_fabric::placement::view_digest(candidates);
        let mut nodes = [local; MAX_NODES];
        let len = candidates.len().min(MAX_NODES);
        for (slot, (node, _generation)) in nodes.iter_mut().zip(candidates.iter()).take(len) {
            *slot = *node;
        }
        let changed = digest != previous.digest || degraded != previous.degraded;
        if !changed {
            return Self {
                nodes,
                len,
                local,
                digest,
                degraded,
                epoch: previous.epoch,
                since: previous.since,
                left_at: previous.left_at,
                recent: previous.recent,
                recent_candidates: previous.recent_candidates,
            };
        }
        let mut left_at = previous.left_at;
        for previous_node in previous.nodes() {
            if !nodes[..len].contains(previous_node) {
                mark_left(&mut left_at, *previous_node, now);
            }
        }
        for node in &nodes[..len] {
            clear_left(&mut left_at, *node);
        }
        let mut recent = previous.recent;
        recent.rotate_right(1);
        recent[0] = previous.digest;
        let mut recent_candidates = previous.recent_candidates;
        recent_candidates.rotate_right(1);
        recent_candidates[0] = RecentCandidates {
            nodes: previous.nodes,
            len: previous.len,
        };
        Self {
            nodes,
            len,
            local,
            digest,
            degraded,
            epoch: previous.epoch + 1,
            since: now,
            left_at,
            recent,
            recent_candidates,
        }
    }

    pub(crate) fn epoch(&self) -> u64 {
        self.epoch
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn digest(&self) -> u64 {
        self.digest
    }

    pub(crate) fn degraded(&self) -> bool {
        self.degraded
    }

    pub(crate) fn local(&self) -> NodeId {
        self.local
    }

    pub(crate) fn nodes(&self) -> &[NodeId] {
        &self.nodes[..self.len]
    }

    /// 当前视图被确认（发布）的时刻；接管门控用它与进程就绪时刻取较大值，
    /// 判断视图是否已经稳定超过任何前任的租约寿命。
    pub(crate) fn since(&self) -> Instant {
        self.since
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn recent(&self) -> &[u64] {
        &self.recent
    }

    /// 最近 4 次视图变化之前的候选集快照，供接管门控推导前任集合；覆盖多
    /// 次连续抖动导致的多跳前任链，见设计 §5.2 步骤 2。
    pub(crate) fn recent_candidates(&self) -> impl Iterator<Item = &[NodeId]> {
        self.recent_candidates
            .iter()
            .filter(|snapshot| snapshot.len > 0)
            .map(RecentCandidates::as_slice)
    }

    /// 某节点最近一次从候选集消失的时刻；`None` 表示它仍在视图里，或者从未
    /// 被有界环记录过——调用方必须把 `None` 当「还不能确定它已经走了」处
    /// 理，不能当「它一直都在」，否则会把有界淘汰误判成安全信号。
    pub(crate) fn left_at(&self, node: NodeId) -> Option<Instant> {
        self.left_at
            .iter()
            .flatten()
            .find(|(n, _)| *n == node)
            .map(|(_, at)| *at)
    }
}

fn mark_left(left_at: &mut [Option<(NodeId, Instant)>; MAX_NODES], node: NodeId, now: Instant) {
    if let Some(existing) = left_at.iter_mut().flatten().find(|(n, _)| *n == node) {
        existing.1 = now;
        return;
    }
    if let Some(empty) = left_at.iter_mut().find(|slot| slot.is_none()) {
        *empty = Some((node, now));
        return;
    }
    // 有界环已满：覆盖最早的一条。claim.rs 拿到 `None` 只会更保守地重试，不
    // 会因为查不到而误判「它还活着」，所以淘汰最旧的记录是安全的。
    let oldest = left_at
        .iter_mut()
        .enumerate()
        .min_by_key(|(_, slot)| slot.expect("full ring has no None slots").1)
        .map(|(index, _)| index)
        .expect("MAX_NODES > 0");
    left_at[oldest] = Some((node, now));
}

fn clear_left(left_at: &mut [Option<(NodeId, Instant)>; MAX_NODES], node: NodeId) {
    for slot in left_at.iter_mut() {
        if slot.is_some_and(|(n, _)| n == node) {
            *slot = None;
        }
    }
}
