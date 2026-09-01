use super::*;

/// 定长 32 项的放置候选快照，含本机，按 NodeId 升序。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResidentHosts {
    entries: [(NodeId, u64); MAX_NODES],
    len: usize,
    degraded: bool,
}

impl ResidentHosts {
    pub fn as_slice(&self) -> &[(NodeId, u64)] {
        &self.entries[..self.len]
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// true 表示候选集为空或本机已越过 `MAX_NODES` 上限，放置必须 fail-closed。
    pub fn degraded(&self) -> bool {
        self.degraded
    }
}

impl FabricHandle {
    /// 候选集只读 membership 投影，是确定性纯函数；不用
    /// `eligible_task_load_snapshot()`，它额外要求活跃 TCP session，
    /// 这是每节点非对称的事实，用它做放置会直接制造双 owner。
    pub fn resident_hosts(&self) -> ResidentHosts {
        let members = self.inner.members.load();
        let mut candidates: Vec<(NodeId, u64)> = members
            .values()
            .filter(|peer| {
                peer.accepting
                    && peer.task_gates.contains(TaskAdmissionGates::EXTERNAL_ROOT)
                    && peer.capabilities.contains(NodeCapabilities::TASK_EXECUTION)
                    && peer.resident_hosting
            })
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
        {
            candidates.push((self.inner.local_id, self.inner.generation));
        }
        candidates.sort_unstable_by_key(|(node, _)| *node);
        let mut entries = [(NodeId(0), 0u64); MAX_NODES];
        let len = candidates.len().min(MAX_NODES);
        entries[..len].copy_from_slice(&candidates[..len]);
        ResidentHosts {
            entries,
            len,
            degraded: !self.within_node_limit() || len == 0,
        }
    }

    /// 是否把本机纳入放置候选集。默认 false：只有真正装了 Resident/Livewire
    /// runtime 的进程才应当被 HRW/Pinned 选中。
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
}
