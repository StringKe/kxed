//! 放置视图不可变快照：维护有序候选节点集、视图 epoch、降级标记与近期离开节点环形记录。

use super::Locate;
use crate::fabric::placement::hrw_winner;
use crate::fabric::{NodeId, MAX_NODES};
use tokio::time::Instant;

/// 近期视图摘要环形缓冲容量，用于诊断记录。
const RECENT_DIGESTS: usize = 4;

/// 近期离开节点槽位数，取 `2 * MAX_NODES` 以容纳整集群滚动重启期间单个接管窗口内的全部离开事件。
const LEFT_AT_SLOTS: usize = 2 * MAX_NODES;

/// 单条节点离开记录；降级视图下的离开缺乏法定人数背书，待恢复健康视图后确认并重算起始时刻。
#[derive(Clone, Copy)]
struct Departure {
    node: NodeId,
    at: Instant,
    confirmed: bool,
}

/// 单次放置视图只读快照：每次成员变更基于前一份快照纯函数式构建新快照。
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
    left_at_evicted: u64,
    /// 最近一次在健康视图下挤出窗口内离开记录的时刻，作为溢出后等待前任持有期结束的起点。
    overflow_safe_since: Option<Instant>,
    /// 环形缓冲溢出发生在降级视图内且尚未获得健康视图确认。
    overflow_unconfirmed: bool,
    excluded: [NodeId; MAX_NODES],
    excluded_len: usize,
}

impl PlacementView {
    /// 构造进程启动初期的占位视图；初始标记 `degraded = true` 以在候选集确认前拒绝冷激活。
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
            overflow_safe_since: None,
            overflow_unconfirmed: false,
            excluded: [local; MAX_NODES],
            excluded_len: 0,
        }
    }

    /// 基于最新候选集构建下一份视图快照；仅当候选摘要或降级状态变化时推进 `epoch` 并更新离开记录。
    pub(crate) fn build(
        local: NodeId,
        previous: &PlacementView,
        candidates: &[(NodeId, u64)],
        degraded: bool,
        now: Instant,
        horizon: Instant,
    ) -> Self {
        let digest = crate::fabric::placement::view_digest(candidates);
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
                overflow_safe_since: previous.overflow_safe_since,
                overflow_unconfirmed: previous.overflow_unconfirmed,
                excluded: previous.excluded,
                excluded_len: previous.excluded_len,
            };
        }
        let mut left_at = previous.left_at;
        let mut evicted = previous.left_at_evicted;
        let mut overflow_safe_since = previous.overflow_safe_since;
        let mut overflow_unconfirmed = previous.overflow_unconfirmed;
        let mut overflowed = false;
        for previous_node in previous.nodes() {
            if !nodes[..len].contains(previous_node) {
                let lost = mark_left(&mut left_at, *previous_node, now, horizon);
                evicted += u64::from(lost);
                overflowed |= lost;
            }
        }
        // 仅健康视图能确认被挤出的前任已离开候选集并开始计时；降级期间发生的溢出留待恢复健康后起算。
        if overflowed {
            overflow_safe_since = (!degraded).then_some(now);
            overflow_unconfirmed = degraded;
        } else if !degraded && overflow_unconfirmed {
            overflow_safe_since = Some(now);
            overflow_unconfirmed = false;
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
            overflow_safe_since,
            overflow_unconfirmed,
            excluded: previous.excluded,
            excluded_len: previous.excluded_len,
        }
    }

    /// 记录仍在 gossip 成员表内但因探针静默被法定人数排除出候选集的节点。
    pub(crate) fn with_excluded(mut self, excluded: &[NodeId]) -> Self {
        let len = excluded.len().min(MAX_NODES);
        self.excluded[..len].copy_from_slice(&excluded[..len]);
        self.excluded_len = len;
        self
    }

    pub(crate) fn excluded(&self) -> &[NodeId] {
        &self.excluded[..self.excluded_len]
    }

    pub(crate) fn left_at_evicted(&self) -> u64 {
        self.left_at_evicted
    }

    /// 返回免握手与 `Cleared` 结论的安全计时锚点；溢出尚未经健康视图确认时返回 `None`。
    pub(crate) fn overflow_anchor(&self, fallback: Instant) -> Option<Instant> {
        if self.overflow_unconfirmed {
            return None;
        }
        Some(
            self.overflow_safe_since
                .map_or(fallback, |at| at.max(fallback)),
        )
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

    pub(crate) fn hosts_local(&self) -> bool {
        !self.degraded && self.nodes().contains(&self.local)
    }

    pub(super) fn locate(&self, digest: &[u8; 16]) -> Locate {
        match hrw_winner(*digest, self.nodes()) {
            Some(node) if node == self.local => Locate::Local(self.epoch),
            Some(node) => Locate::Foreign(node),
            None => Locate::Degraded,
        }
    }

    pub(crate) fn since(&self) -> Instant {
        self.since
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn recent(&self) -> &[u64] {
        &self.recent
    }

    /// 枚举在 `since` 之后确认离开或尚未确认离开的节点，供接管门控拼装前任集合。
    pub(crate) fn recently_left(&self, since: Instant) -> impl Iterator<Item = NodeId> + '_ {
        self.left_at
            .iter()
            .flatten()
            .filter(move |departure| !departure.confirmed || departure.at >= since)
            .map(|departure| departure.node)
    }

    /// 返回健康视图确认 `node` 离开候选集的时刻；仍在候选集、离开未确认或记录已被淘汰时返回 `None`。
    pub(crate) fn left_at(&self, node: NodeId) -> Option<Instant> {
        self.left_at
            .iter()
            .flatten()
            .find(|departure| departure.node == node && departure.confirmed)
            .map(|departure| departure.at)
    }
}

/// 登记节点离开事件，优先复用同节点槽位、空槽或已超出 `horizon` 的过期槽位；挤掉窗口内有效记录时返回 `true`。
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
