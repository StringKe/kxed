pub(super) mod echo;
pub(super) mod probe;
mod silence;

use super::*;
use crate::placement::{projection_digest, MemberFacts};
use silence::PlacementExclusion;

/// 放置 fail-closed 的原因；`None` 表示可以放置。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DegradedReason {
    /// 候选集为空（本机未 hosting 且没有任何合格对端）。
    Empty,
    /// 本机已越过 `MAX_NODES` 上限。
    OverLimit,
    /// 与本机发布相同视图指纹的成员数（含本机）低于 `fabric.placement.quorum`。
    Quorum,
    /// `fabric.placement.quorum` 持续不大于当前活节点数的一半：对称分区时
    /// 两侧都能凑满 quorum，唯一 owner 不再有保证，只能 fail-closed。
    QuorumUndersized,
}

/// undersized 必须连续成立这么久才 fail-closed。滚动扩容与冷启动会正常经过
/// undersized，无 grace 的直接关闭会把每次扩容都变成一次放置中断。
pub(super) const QUORUM_UNDERSIZED_GRACE: Duration = Duration::from_secs(30);

/// 视图一致性判定：本机的投影指纹、与之一致的成员数（含本机）和所需 quorum。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlacementAgreement {
    pub view: u64,
    pub agreeing: usize,
    pub quorum: usize,
}

impl PlacementAgreement {
    pub fn holds(&self) -> bool {
        self.agreeing >= self.quorum
    }
}

/// 显式内存 Cron 的放置判定，与 [`ResidentHosts`] 共用同一条 fail-closed 规则。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SchedulerPlacement {
    degraded: Option<DegradedReason>,
    agreement: PlacementAgreement,
}

impl SchedulerPlacement {
    /// false 表示本机不得发放任何 Cron 归属，原因见 [`Self::degraded_reason`]。
    pub fn holds(&self) -> bool {
        self.degraded.is_none()
    }

    pub fn degraded_reason(&self) -> Option<DegradedReason> {
        self.degraded
    }

    pub fn agreement(&self) -> PlacementAgreement {
        self.agreement
    }
}

/// 定长 32 项的放置候选快照，含本机，按 NodeId 升序。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResidentHosts {
    entries: [(NodeId, u64); MAX_NODES],
    len: usize,
    excluded: [NodeId; MAX_NODES],
    excluded_len: usize,
    degraded: Option<DegradedReason>,
    agreement: PlacementAgreement,
}

impl ResidentHosts {
    pub fn as_slice(&self) -> &[(NodeId, u64)] {
        &self.entries[..self.len]
    }

    /// 仍在 gossip membership 里、但被 quorum 报告为静默而退出候选集的成员（可能含本机），升序。
    /// 它们可能仍以旧视图持有 key，接管方不能把它们当作已离开。
    pub fn excluded(&self) -> &[NodeId] {
        &self.excluded[..self.excluded_len]
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// true 表示放置必须 fail-closed，原因见 [`Self::degraded_reason`]。
    pub fn degraded(&self) -> bool {
        self.degraded.is_some()
    }

    pub fn degraded_reason(&self) -> Option<DegradedReason> {
        self.degraded
    }

    pub fn agreement(&self) -> PlacementAgreement {
        self.agreement
    }
}

fn hosts_residents(peer: &LivePeer, excluded: &[NodeId]) -> bool {
    peer.accepting
        && peer.task_gates.contains(TaskAdmissionGates::EXTERNAL_ROOT)
        && peer.capabilities.contains(NodeCapabilities::TASK_EXECUTION)
        && peer.resident_hosting
        && excluded.binary_search(&peer.id).is_err()
}

/// 被排除的成员按不 hosting、不具备 `TASK_SCHEDULING` 计入：候选集不同的两个进程指纹也必须不同。
fn masked(facts: MemberFacts, excluded: &PlacementExclusion) -> MemberFacts {
    let mut capabilities = facts.capabilities;
    if excluded.excludes_scheduling(facts.node) {
        capabilities.remove(NodeCapabilities::TASK_SCHEDULING);
    }
    MemberFacts {
        capabilities,
        resident_hosting: facts.resident_hosting && !excluded.excludes_hosting(facts.node),
        ..facts
    }
}

impl FabricHandle {
    fn local_facts(&self) -> MemberFacts {
        MemberFacts {
            node: self.inner.local_id,
            generation: self.inner.generation,
            accepting: self.is_accepting(),
            task_gates: self.task_admission_gates(),
            capabilities: self.inner.capabilities,
            resident_hosting: self.resident_hosting(),
        }
    }

    fn projection_digest_of(
        &self,
        members: &MembershipProjection,
        excluded: &PlacementExclusion,
    ) -> u64 {
        let facts: Vec<MemberFacts> = members
            .values()
            .map(LivePeer::facts)
            .chain(std::iter::once(self.local_facts()))
            .map(|facts| masked(facts, excluded))
            .collect();
        projection_digest(&facts)
    }

    /// 本机当前 membership 投影（含本机事实）的指纹；mesh loop 每 tick 把它作为
    /// gossip kv `placement_view` 发布，对端据此判断是否与本机看到同一个集群。
    #[doc(hidden)]
    pub fn local_projection_digest(&self) -> u64 {
        let members = self.inner.members.load();
        self.projection_digest_of(&members, &self.placement_excluded(&members))
    }

    /// 视图一致性判定。`quorum` 为 1（单进程部署）时恒成立。
    #[doc(hidden)]
    pub fn placement_agreement(&self) -> PlacementAgreement {
        let members = self.inner.members.load();
        self.agreement_of(&members, &self.placement_excluded(&members))
    }

    /// 显式内存 Cron 的 HRW 候选集：scheduling 资格成员去掉静默排除的 scheduler。候选集与判定出自同一份
    /// membership 快照，否则两者之间的一次视图变化会让 owner 判定用上另一份视图的 agreement。
    #[doc(hidden)]
    pub fn with_placement_schedulers<R>(
        &self,
        select: impl FnOnce(&[NodeId], SchedulerPlacement) -> R,
    ) -> R {
        let members = self.inner.members.load();
        let excluded = self.placement_excluded(&members);
        let agreement = self.agreement_of(&members, &excluded);
        self.with_eligible_in(
            &members,
            NodeCapabilities::TASK_SCHEDULING,
            &excluded.scheduling,
            |nodes| {
                let degraded = self.placement_degraded(nodes.len(), agreement);
                select(
                    nodes,
                    SchedulerPlacement {
                        degraded,
                        agreement,
                    },
                )
            },
        )
    }

    fn placement_degraded(
        &self,
        candidates: usize,
        agreement: PlacementAgreement,
    ) -> Option<DegradedReason> {
        if !self.within_node_limit() {
            Some(DegradedReason::OverLimit)
        } else if self.quorum_undersized_beyond_grace() {
            Some(DegradedReason::QuorumUndersized)
        } else if candidates == 0 {
            Some(DegradedReason::Empty)
        } else if !agreement.holds() {
            Some(DegradedReason::Quorum)
        } else {
            None
        }
    }

    fn agreement_of(
        &self,
        members: &MembershipProjection,
        excluded: &PlacementExclusion,
    ) -> PlacementAgreement {
        let view = self.projection_digest_of(members, excluded);
        // 只数经 mesh TCP session 在 TTL 内证实过的对端。gossip kv 的
        // placement_view 副本没有时效上界，落后与领先的进程能同时凑满多数派。
        let agreeing = 1 + members
            .values()
            .filter(|peer| self.inner.placement_probes.agrees(peer.id, view))
            .count();
        PlacementAgreement {
            view,
            agreeing,
            quorum: self.inner.placement_quorum,
        }
    }

    /// 候选集只读 membership 投影，是确定性纯函数；不用
    /// `eligible_task_load_snapshot()`，它额外要求活跃 TCP session，
    /// 这是每节点非对称的事实，用它做放置会直接制造双 owner。
    pub fn resident_hosts(&self) -> ResidentHosts {
        let members = self.inner.members.load();
        let exclusion = self.placement_excluded(&members);
        let agreement = self.agreement_of(&members, &exclusion);
        let excluded_nodes = exclusion.hosting;
        let mut candidates: Vec<(NodeId, u64)> = members
            .values()
            .filter(|peer| hosts_residents(peer, &excluded_nodes))
            .map(|peer| (peer.id, peer.generation))
            .collect();
        if self.is_accepting()
            && self
                .task_admission_gates()
                .contains(TaskAdmissionGates::EXTERNAL_ROOT)
            && self
                .inner
                .capabilities
                .contains(NodeCapabilities::TASK_EXECUTION)
            && self.resident_hosting()
            && excluded_nodes.binary_search(&self.inner.local_id).is_err()
        {
            candidates.push((self.inner.local_id, self.inner.generation));
        }
        candidates.sort_unstable_by_key(|(node, _)| *node);
        let mut entries = [(NodeId(0), 0u64); MAX_NODES];
        let len = candidates.len().min(MAX_NODES);
        entries[..len].copy_from_slice(&candidates[..len]);
        let mut excluded = [NodeId(0); MAX_NODES];
        let excluded_len = excluded_nodes.len().min(MAX_NODES);
        excluded[..excluded_len].copy_from_slice(&excluded_nodes[..excluded_len]);
        let degraded = self.placement_degraded(len, agreement);
        ResidentHosts {
            entries,
            len,
            excluded,
            excluded_len,
            degraded,
            agreement,
        }
    }

    /// 返回（探针指纹与本机当前视图一致的 Resident 候选对端数，候选对端总数）。本机撤销 hosting 后两者相等，
    /// 说明对端的放置已不再选中本机，停机中的旧 owner 据此等待接任者发来的 release 询问。
    #[doc(hidden)]
    pub fn resident_peers_adopted(&self) -> (usize, usize) {
        let members = self.inner.members.load();
        let exclusion = self.placement_excluded(&members);
        let view = self.projection_digest_of(&members, &exclusion);
        members
            .values()
            .filter(|peer| hosts_residents(peer, &exclusion.hosting))
            .fold((0, 0), |(adopted, total), peer| {
                let agrees = self.inner.placement_probes.agrees(peer.id, view);
                (adopted + usize::from(agrees), total + 1)
            })
    }

    /// 是否把本机纳入放置候选集。默认 false：只有真正装了 Resident runtime 或
    /// 有状态会话 plugin 的进程才应当被 HRW/Pinned 选中。
    #[doc(hidden)]
    pub fn set_resident_hosting(&self, hosting: bool) {
        self.inner
            .resident_hosting
            .store(hosting, Ordering::Release);
    }

    #[doc(hidden)]
    pub fn resident_hosting(&self) -> bool {
        self.inner.resident_hosting.load(Ordering::Acquire)
    }

    /// 启动配置里 `fabric.seeds` 非空。N=1 单进程恒为 false。
    #[doc(hidden)]
    pub fn is_clustered(&self) -> bool {
        self.inner.clustered
    }

    /// 本机是否必须按多进程集群处理：`fabric.seeds` 非空，或运行期曾在
    /// membership 投影里观察到远端成员。后半段一旦成立就不再回落，避免
    /// seeds 为空却被别人当 seed 的进程走单进程捷径。
    #[doc(hidden)]
    pub fn in_cluster(&self) -> bool {
        self.inner.clustered || self.inner.observed_peers.load(Ordering::Acquire)
    }

    /// `fabric.node_id` 与 `fabric.generation` 是否由配置显式给定。为 false 时
    /// 每次重启都换一个 NodeId，HRW 放置整体重排，实体归属随之全量迁移。
    #[doc(hidden)]
    pub fn has_explicit_identity(&self) -> bool {
        self.inner.explicit_identity
    }

    /// 生效的 `fabric.placement.quorum`。
    #[doc(hidden)]
    pub fn placement_quorum(&self) -> usize {
        self.inner.placement_quorum
    }

    /// quorum 不大于活节点数高水位的一半：对称分区时两侧都可能成立，
    /// 唯一 owner 不再有保证。
    #[doc(hidden)]
    pub fn placement_quorum_undersized(&self) -> bool {
        self.inner.quorum_undersized.load(Ordering::Acquire)
    }

    fn quorum_undersized_beyond_grace(&self) -> bool {
        self.inner
            .undersized_since
            .lock()
            .is_some_and(|since| since.elapsed() >= QUORUM_UNDERSIZED_GRACE)
    }
}
