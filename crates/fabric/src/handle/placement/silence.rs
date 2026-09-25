//! 静默成员排除：只断 Fabric session 而 gossip 仍通时，被隔离进程留在 gossip membership 里，名下 key 整个分区期间不可用。
//! 每个进程把超过 `PLACEMENT_PROBE_SILENCE` 收不到探针的成员发布成 gossip kv `placement_silent`，
//! 被至少 quorum 个成员（含本机）同时报告的成员退出放置候选集。协议与接管等待见 `docs/RESIDENT.md` 第 7 节。

use super::probe::{PLACEMENT_PROBE_SILENCE, PLACEMENT_PROBE_TTL};
use crate::handle::*;
use tokio::time::Instant;

/// 恢复期内相邻探针的最大间隔；超过就重新计时，稀疏穿过的探针凑不满一个 TTL。
const RECOVERY_GAP: Duration = Duration::from_secs(1);

/// `last` 是最后一次收到探针的时刻；成员第一次出现或换代时从当下起算，没建好 session 的新成员也要沉默满时限才被报告。
struct Heard {
    generation: u64,
    last: Instant,
    reported: bool,
    recovering_since: Option<Instant>,
}

impl Heard {
    fn fresh(generation: u64, now: Instant) -> Self {
        Self {
            generation,
            last: now,
            reported: false,
            recovering_since: None,
        }
    }
}

#[derive(Default)]
pub(in crate::handle) struct SilenceLedger {
    heard: Mutex<HashMap<NodeId, Heard>>,
    reports: Mutex<Vec<NodeId>>,
    last_observe: Mutex<Option<Instant>>,
}

impl SilenceLedger {
    pub(super) fn probe(&self, node: NodeId) {
        let now = Instant::now();
        if let Some(entry) = self.heard.lock().get_mut(&node) {
            let continuous = entry
                .recovering_since
                .is_some_and(|_| now.duration_since(entry.last) <= RECOVERY_GAP);
            if entry.reported && !continuous {
                entry.recovering_since = Some(now);
            }
            entry.last = now;
        }
    }

    /// 按当前 membership 更新记账并重算本机报告，返回报告是否变化。
    fn observe(&self, members: &MembershipProjection) -> bool {
        let now = Instant::now();
        // 本机 tick 自己停过（SIGSTOP、长时间调度饥饿）时，这段沉默不能算到对端头上。
        let stalled = self
            .last_observe
            .lock()
            .replace(now)
            .is_some_and(|previous| now.duration_since(previous) > PLACEMENT_PROBE_TTL);
        let mut heard = self.heard.lock();
        heard.retain(|node, _| members.contains_key(node));
        for peer in members.values() {
            let entry = heard
                .entry(peer.id)
                .or_insert_with(|| Heard::fresh(peer.generation, now));
            if entry.generation != peer.generation {
                *entry = Heard::fresh(peer.generation, now);
            }
            if stalled {
                entry.last = now;
                entry.recovering_since = None;
            } else {
                advance(entry, now);
            }
        }
        let mut reports: Vec<NodeId> = heard
            .iter()
            .filter(|(_, entry)| entry.reported)
            .map(|(node, _)| *node)
            .collect();
        drop(heard);
        reports.sort_unstable();
        let mut current = self.reports.lock();
        let changed = *current != reports;
        *current = reports;
        changed
    }

    fn reports(&self) -> Vec<NodeId> {
        self.reports.lock().clone()
    }
}

/// 撤销报告要求探针以不超过 [`RECOVERY_GAP`] 的间隔连续到达满一个 TTL：零星穿过的帧不能让成员在候选集里反复进出。
fn advance(entry: &mut Heard, now: Instant) {
    let silence = now.duration_since(entry.last);
    if silence > PLACEMENT_PROBE_SILENCE {
        entry.reported = true;
        entry.recovering_since = None;
    } else if silence > PLACEMENT_PROBE_TTL {
        entry.recovering_since = None;
    } else if entry
        .recovering_since
        .is_some_and(|since| now.duration_since(since) >= PLACEMENT_PROBE_TTL)
    {
        entry.reported = false;
        entry.recovering_since = None;
    }
}

impl FabricHandle {
    /// mesh tick 调用：刷新本机报告与排除计数，返回本机报告是否变化。
    pub(in crate::handle) fn observe_placement_silence(
        &self,
        members: &MembershipProjection,
    ) -> bool {
        let changed = self.inner.placement_probes.silence.observe(members);
        let excluded = self.placement_excluded(members);
        self.inner
            .metrics
            .placement_excluded_peers
            .store(excluded.len() as u64, Ordering::Relaxed);
        changed
    }

    pub(in crate::handle) fn placement_silent_reports(&self) -> Vec<NodeId> {
        self.inner.placement_probes.silence.reports()
    }

    /// 被至少 quorum 个报告者（含本机）同时报告、且声明 hosting 的成员，升序。quorum 小于 2 时本机一票就够，不做排除。
    /// 报告者与被报告者都必须在当前 membership 里，已离开进程留下的陈旧报告不再计数；
    /// 各进程按同一份 gossip 数据得出同一结论，分歧期间视图指纹不同而 degraded。
    pub(in crate::handle) fn placement_excluded(
        &self,
        members: &MembershipProjection,
    ) -> Vec<NodeId> {
        if self.inner.placement_quorum < 2 {
            return Vec::new();
        }
        let local = self.inner.local_id;
        let local_reports = self.placement_silent_reports();
        let reporters = std::iter::once((local, local_reports.as_slice())).chain(
            members
                .values()
                .map(|peer| (peer.id, peer.placement_silent.as_slice())),
        );
        let mut counts: Vec<(NodeId, usize)> = Vec::new();
        for (reporter, reported) in reporters {
            for node in reported {
                if *node == reporter || (*node != local && !members.contains_key(node)) {
                    continue;
                }
                match counts.iter_mut().find(|(counted, _)| counted == node) {
                    Some((_, count)) => *count += 1,
                    None => counts.push((*node, 1)),
                }
            }
        }
        let mut excluded: Vec<NodeId> = counts
            .into_iter()
            .filter(|(node, count)| {
                *count >= self.inner.placement_quorum && self.declares_hosting(members, *node)
            })
            .map(|(node, _)| node)
            .collect();
        excluded.sort_unstable();
        excluded
    }

    fn declares_hosting(&self, members: &MembershipProjection, node: NodeId) -> bool {
        match members.get(&node) {
            Some(peer) => peer.resident_hosting,
            None => self.resident_hosting(),
        }
    }
}
