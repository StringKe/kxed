//! 静默成员排除：只断 Fabric session 而 gossip 仍通时，被隔离进程留在 gossip membership 里，名下 key 整个分区期间不可用。
//! 每个进程把超过 `PLACEMENT_PROBE_SILENCE` 收不到探针的成员发布成 gossip kv `placement_silent`，被至少 quorum 个成员（含本机）同时报告的成员退出放置候选集。协议与接管等待见 `capabilities/resident/docs/RESIDENT.md` 第 7 节。

use super::probe::{PLACEMENT_PROBE_SILENCE, PLACEMENT_PROBE_TTL};
use crate::fabric::handle::{FabricHandle, MembershipProjection};
use crate::fabric::types::{NodeId, ProcessCapabilities};
use parking_lot::Mutex;
use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::time::Duration;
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

/// 按角色的静默排除集，均升序：`hosting` 退出 Resident 候选集，`scheduling` 退出显式内存 Cron 候选集。
#[derive(Default)]
pub(in crate::fabric::handle) struct PlacementExclusion {
    pub(in crate::fabric::handle) hosting: Vec<NodeId>,
    pub(in crate::fabric::handle) scheduling: Vec<NodeId>,
}

impl PlacementExclusion {
    pub(in crate::fabric::handle) fn excludes_hosting(&self, node: NodeId) -> bool {
        self.hosting.binary_search(&node).is_ok()
    }

    pub(in crate::fabric::handle) fn excludes_scheduling(&self, node: NodeId) -> bool {
        self.scheduling.binary_search(&node).is_ok()
    }

    fn union_len(&self) -> usize {
        self.hosting.len()
            + self
                .scheduling
                .iter()
                .filter(|node| !self.excludes_hosting(**node))
                .count()
    }
}

#[derive(Clone, Copy)]
enum Role {
    Hosting,
    Scheduling,
}

/// 一个角色的截断状态：某层会排空本角色时停止，保留此前已排除的层。
struct RoleCut {
    role: Role,
    excluded: Vec<NodeId>,
    stopped: bool,
}

impl RoleCut {
    fn new(role: Role) -> Self {
        Self {
            role,
            excluded: Vec::new(),
            stopped: false,
        }
    }

    fn into_sorted(mut self) -> Vec<NodeId> {
        self.excluded.sort_unstable();
        self.excluded
    }
}

/// 持续饥饿时每个 tick 都可能判定停顿，warn 按窗口限频，次数看 `kxed_fabric_mesh_tick_stall_total`。
const STALL_LOG_WINDOW: Duration = Duration::from_secs(60);

#[derive(Default)]
struct StallLog {
    logged_at: Option<Instant>,
    suppressed: u64,
}

#[derive(Default)]
pub(in crate::fabric::handle) struct SilenceLedger {
    heard: Mutex<HashMap<NodeId, Heard>>,
    reports: Mutex<Vec<NodeId>>,
    last_observe: Mutex<Option<Instant>>,
    stall_log: Mutex<StallLog>,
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

    /// 按当前 membership 更新记账并重算本机报告，返回报告是否变化与本机 tick 停顿的时长。
    fn observe(&self, members: &MembershipProjection) -> (bool, Option<Duration>) {
        let now = Instant::now();
        // 本机 tick 自己停过（SIGSTOP、长时间调度饥饿）时，这段沉默不能算到对端头上。
        let stall = self
            .last_observe
            .lock()
            .replace(now)
            .map(|previous| now.duration_since(previous))
            .filter(|gap| *gap > PLACEMENT_PROBE_TTL);
        let stalled = stall.is_some();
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
        (changed, stall)
    }

    fn reports(&self) -> Vec<NodeId> {
        self.reports.lock().clone()
    }

    /// 返回 `Some(窗口内省略的次数)` 表示本次应写日志。
    fn admit_stall_log(&self) -> Option<u64> {
        let now = Instant::now();
        let mut log = self.stall_log.lock();
        if log
            .logged_at
            .is_some_and(|logged_at| now.duration_since(logged_at) < STALL_LOG_WINDOW)
        {
            log.suppressed += 1;
            return None;
        }
        log.logged_at = Some(now);
        Some(std::mem::take(&mut log.suppressed))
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
    pub(in crate::fabric::handle) fn observe_placement_silence(
        &self,
        members: &MembershipProjection,
    ) -> bool {
        let silence = &self.inner.placement_probes.silence;
        let (changed, stall) = silence.observe(members);
        if let Some(stall) = stall {
            self.inner
                .metrics
                .mesh_tick_stall
                .fetch_add(1, Ordering::Relaxed);
            if let Some(suppressed) = silence.admit_stall_log() {
                tracing::warn!(
                    stall_ms = stall.as_millis() as u64,
                    suppressed,
                    "fabric mesh tick stalled; peers may report this node as placement silent"
                );
            }
        }
        let excluded = self.placement_excluded(members);
        self.inner
            .metrics
            .placement_excluded_peers
            .store(excluded.union_len() as u64, Ordering::Relaxed);
        changed
    }

    pub(in crate::fabric::handle) fn placement_silent_reports(&self) -> Vec<NodeId> {
        self.inner.placement_probes.silence.reports()
    }

    /// 逐层剥离被 quorum 个报告者（含本机）同时报告的成员：每层取被报告最多的一批，按角色排除其中声明该角色的成员，剔除该批成员发出的报告后重算。
    /// 被隔离的进程会报告所有人，先剥掉它可避免其选票把仅链路抖动的成员推过门槛；各角色在会排空本角色的层单独停止，报告图对称时谁也分辨不出。quorum 小于 2 时不做排除。
    pub(in crate::fabric::handle) fn placement_excluded(
        &self,
        members: &MembershipProjection,
    ) -> PlacementExclusion {
        let quorum = self.inner.placement_quorum;
        if quorum < 2 {
            return PlacementExclusion::default();
        }
        let local = self.inner.local_id;
        let local_reports = self.placement_silent_reports();
        let mut reporters: Vec<(NodeId, &[NodeId])> =
            std::iter::once((local, local_reports.as_slice()))
                .chain(
                    members
                        .values()
                        .map(|peer| (peer.id, peer.placement_silent.as_slice())),
                )
                .collect();
        let mut peeled: Vec<NodeId> = Vec::new();
        let mut cuts = [RoleCut::new(Role::Hosting), RoleCut::new(Role::Scheduling)];
        loop {
            let counts: Vec<(NodeId, usize)> = tally(local, members, &reporters)
                .into_iter()
                .filter(|(node, count)| *count >= quorum && !peeled.contains(node))
                .collect();
            let Some(top) = counts.iter().map(|(_, count)| *count).max() else {
                break;
            };
            let layer: Vec<NodeId> = counts
                .into_iter()
                .filter(|(_, count)| *count == top)
                .map(|(node, _)| node)
                .collect();
            for cut in cuts.iter_mut().filter(|cut| !cut.stopped) {
                let role = cut.role;
                let next: Vec<NodeId> = cut
                    .excluded
                    .iter()
                    .copied()
                    .chain(
                        layer
                            .iter()
                            .copied()
                            .filter(|node| self.declares(members, *node, role)),
                    )
                    .collect();
                if self.some_outside(members, role, &next) {
                    cut.excluded = next;
                } else {
                    cut.stopped = true;
                }
            }
            if cuts.iter().all(|cut| cut.stopped) {
                break;
            }
            reporters.retain(|(reporter, _)| !layer.contains(reporter));
            peeled.extend(layer);
        }
        let [hosting, scheduling] = cuts;
        PlacementExclusion {
            hosting: hosting.into_sorted(),
            scheduling: scheduling.into_sorted(),
        }
    }

    fn declares(&self, members: &MembershipProjection, node: NodeId, role: Role) -> bool {
        match (role, members.get(&node)) {
            (Role::Hosting, Some(peer)) => peer.resident_hosting,
            (Role::Hosting, None) => self.is_resident_hosting(),
            (Role::Scheduling, Some(peer)) => peer
                .capabilities
                .contains(ProcessCapabilities::TASK_SCHEDULING),
            (Role::Scheduling, None) => self
                .inner
                .capabilities
                .contains(ProcessCapabilities::TASK_SCHEDULING),
        }
    }

    fn some_outside(
        &self,
        members: &MembershipProjection,
        role: Role,
        excluded: &[NodeId],
    ) -> bool {
        std::iter::once(self.inner.local_id)
            .chain(members.keys().copied())
            .any(|node| self.declares(members, node, role) && !excluded.contains(&node))
    }
}

/// 报告者与被报告者都必须在当前 membership 里，已离开进程留下的过期报告与自报均跳过不计。
fn tally(
    local: NodeId,
    members: &MembershipProjection,
    reporters: &[(NodeId, &[NodeId])],
) -> Vec<(NodeId, usize)> {
    let mut counts: Vec<(NodeId, usize)> = Vec::new();
    for (reporter, reported) in reporters {
        for node in *reported {
            if node == reporter || (*node != local && !members.contains_key(node)) {
                continue;
            }
            match counts.iter_mut().find(|(counted, _)| counted == node) {
                Some((_, count)) => *count += 1,
                None => counts.push((*node, 1)),
            }
        }
    }
    counts
}
