//! 放置视图快照本身：候选集、epoch、degraded 与去抖历史。构建是纯函数，
//! 不依赖 `FabricHandle`，可以脱离网络直接单元测试；跨进程通信是
//! [`super::watch`] 与 [`super::claim`] 的事。

use super::Locate;
use kxed_fabric::placement::hrw_winner;
use kxed_fabric::{NodeId, MAX_NODES};
use tokio::time::Instant;

/// 去抖用的历史 digest 窗口大小，只服务于测试与诊断，不参与接管门控。
const RECENT_DIGESTS: usize = 4;

/// `left_at` 的槽位数。一个 takeover window 内的「离开」事件数与活节点数不是
/// 同一个量纲：整体滚动重启会让每个进程各离开一次，用活节点上限当历史容量会
/// 在窗口未过时就淘汰掉真实前任，握手因此漏掉它们。
const LEFT_AT_SLOTS: usize = 2 * MAX_NODES;

/// 一条离开记录。degraded 视图里的离开没有 quorum 背书，前任可能仍凭其他成员的探针续约，
/// 所以 `at` 在本机第一次得到非 degraded 视图时重新起算，此前 `confirmed` 为假。
#[derive(Clone, Copy)]
struct Departure {
    node: NodeId,
    at: Instant,
    confirmed: bool,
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
    left_at: [Option<Departure>; LEFT_AT_SLOTS],
    recent: [u64; RECENT_DIGESTS],
    /// 窗口内的 `left_at` 记录被挤掉的累计次数。这是 fail-open：被挤掉的前任
    /// 不会进入握手目标集，接管会在没有探测过它的情况下放行，必须可观测。
    left_at_evicted: u64,
    excluded: [NodeId; MAX_NODES],
    excluded_len: usize,
}

impl PlacementView {
    /// 进程刚启动、watch loop 还没跑过第一次 tick 时的占位视图；`degraded =
    /// true` 让 locate_new() 在候选集确认前一律拒绝新的冷激活，不会误判本机是唯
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
            left_at: [None; LEFT_AT_SLOTS],
            recent: [0; RECENT_DIGESTS],
            left_at_evicted: 0,
            excluded: [local; MAX_NODES],
            excluded_len: 0,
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
        horizon: Instant,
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
                left_at_evicted: previous.left_at_evicted,
                excluded: previous.excluded,
                excluded_len: previous.excluded_len,
            };
        }
        let mut left_at = previous.left_at;
        let mut evicted = previous.left_at_evicted;
        for previous_node in previous.nodes() {
            if !nodes[..len].contains(previous_node) {
                evicted += u64::from(mark_left(&mut left_at, *previous_node, now, horizon));
            }
        }
        for node in &nodes[..len] {
            clear_left(&mut left_at, *node);
        }
        if !degraded {
            confirm_left(&mut left_at, now);
        }
        let mut recent = previous.recent;
        recent.rotate_right(1);
        recent[0] = previous.digest;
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
            left_at_evicted: evicted,
            excluded: previous.excluded,
            excluded_len: previous.excluded_len,
        }
    }

    /// 记下仍在 gossip membership 里、却因静默被 quorum 排除出候选集的成员（`ResidentHosts::excluded`）。
    pub(crate) fn with_excluded(mut self, excluded: &[NodeId]) -> Self {
        let len = excluded.len().min(MAX_NODES);
        self.excluded[..len].copy_from_slice(&excluded[..len]);
        self.excluded_len = len;
        self
    }

    pub(crate) fn excluded(&self) -> &[NodeId] {
        &self.excluded[..self.excluded_len]
    }

    /// 见 `left_at_evicted` 字段说明；`watch` 每次发布视图时同步到指标。
    pub(crate) fn left_at_evicted(&self) -> u64 {
        self.left_at_evicted
    }

    pub(crate) fn epoch(&self) -> u64 {
        self.epoch
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn digest(&self) -> u64 {
        self.digest
    }

    pub(crate) fn is_degraded(&self) -> bool {
        self.degraded
    }

    pub(crate) fn local(&self) -> NodeId {
        self.local
    }

    pub(crate) fn nodes(&self) -> &[NodeId] {
        &self.nodes[..self.len]
    }

    /// 非 degraded 的视图里有本机：对端在同一时刻也可能把本机选为 owner。
    pub(crate) fn hosts_local(&self) -> bool {
        !self.degraded && self.nodes().contains(&self.local)
    }

    /// 一次性算出「本机是不是 owner」与「不是的话谁是」。
    pub(super) fn locate(&self, digest: &[u8; 16]) -> Locate {
        match hrw_winner(*digest, self.nodes()) {
            Some(node) if node == self.local => Locate::Local(self.epoch),
            Some(node) => Locate::Foreign(node),
            None => Locate::Degraded,
        }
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

    /// 在 `since` 之后确认离开、或尚未确认离开的节点。接管门控把它们与当前
    /// 候选集并在一起当作「可能仍持有某个 key」的前任全集，不按 HRW 排名裁剪：
    /// 任何在租约寿命内出现过的成员都可能是某个已消失视图的赢家。
    pub(crate) fn recently_left(&self, since: Instant) -> impl Iterator<Item = NodeId> + '_ {
        self.left_at
            .iter()
            .flatten()
            .filter(move |departure| !departure.confirmed || departure.at >= since)
            .map(|departure| departure.node)
    }

    /// 本机在非 degraded 视图里确认某节点离开的时刻；`None` 表示它仍在视图里、离开尚未确认，
    /// 或者从未被有界环记录过——调用方必须把 `None` 当「还不能确定它已经走了」处
    /// 理，不能当「它一直都在」，否则会把有界淘汰误判成安全信号。
    pub(crate) fn left_at(&self, node: NodeId) -> Option<Instant> {
        self.left_at
            .iter()
            .flatten()
            .find(|departure| departure.node == node && departure.confirmed)
            .map(|departure| departure.at)
    }
}

/// 返回是否挤掉了一条仍在窗口内的记录。窗口外的已确认记录先淘汰：`recently_left` 本
/// 来就不会枚举它们，替换掉它们不损失任何信息；只有全部记录都在窗口内时才会真
/// 的丢掉一个可能仍持有 key 的前任，那一次必须被计数。
fn mark_left(
    left_at: &mut [Option<Departure>; LEFT_AT_SLOTS],
    node: NodeId,
    now: Instant,
    horizon: Instant,
) -> bool {
    let departure = Some(Departure {
        node,
        at: now,
        confirmed: false,
    });
    if let Some(existing) = left_at
        .iter_mut()
        .find(|slot| slot.is_some_and(|d| d.node == node))
    {
        *existing = departure;
        return false;
    }
    if let Some(empty) = left_at.iter_mut().find(|slot| slot.is_none()) {
        *empty = departure;
        return false;
    }
    if let Some(stale) = left_at
        .iter_mut()
        .find(|slot| slot.is_some_and(|d| d.confirmed && d.at < horizon))
    {
        *stale = departure;
        return false;
    }
    let oldest = left_at
        .iter()
        .enumerate()
        .min_by_key(|(_, slot)| {
            let d = slot.expect("full ring has no None slots");
            (!d.confirmed, d.at)
        })
        .map(|(index, _)| index)
        .expect("LEFT_AT_SLOTS > 0");
    left_at[oldest] = departure;
    true
}

fn clear_left(left_at: &mut [Option<Departure>; LEFT_AT_SLOTS], node: NodeId) {
    for slot in left_at.iter_mut() {
        if slot.is_some_and(|d| d.node == node) {
            *slot = None;
        }
    }
}

fn confirm_left(left_at: &mut [Option<Departure>; LEFT_AT_SLOTS], now: Instant) {
    for departure in left_at.iter_mut().flatten() {
        if !departure.confirmed {
            departure.at = now;
            departure.confirmed = true;
        }
    }
}
