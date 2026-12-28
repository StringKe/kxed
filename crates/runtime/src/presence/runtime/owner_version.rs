use crate::fabric::{NodeId, Uid};
use crate::presence::types::EVICT_TOMBSTONE_CAPACITY;
use std::collections::HashMap;
use std::hash::{BuildHasher, RandomState};

/// 单个远端 owner 的增量 revision、最近完成的快照 revision 与快照期间的 Evict tombstone。
pub(super) struct OwnerVersion {
    pub(super) generation: u64,
    pub(super) revision: u64,
    snapshot: u64,
    evicted: HashMap<u64, u64>,
    evicted_floor: u64,
    hasher: RandomState,
}

impl OwnerVersion {
    fn new(generation: u64) -> Self {
        Self {
            generation,
            revision: 0,
            snapshot: 0,
            evicted: HashMap::new(),
            evicted_floor: 0,
            hasher: RandomState::new(),
        }
    }

    /// 快照在锁外读取 route，读到的 Entry 可能晚于更新的 Evict 到达，tombstone 挡住它重建已删除的 route。
    /// 只存 uid 的 keyed hash，内存与 uid 长度无关；碰撞只让一条 Entry 被跳过，下一轮快照修复。
    pub(super) fn record_evict(&mut self, uid: &Uid, seq: u64) {
        if self.evicted.len() >= EVICT_TOMBSTONE_CAPACITY {
            self.evicted.clear();
            self.evicted_floor = self.evicted_floor.max(seq);
            return;
        }
        let slot = self.evicted.entry(self.hasher.hash_one(uid)).or_insert(seq);
        *slot = (*slot).max(seq);
    }

    pub(super) fn evicted_since(&self, uid: &Uid, seq: u64) -> bool {
        self.evicted
            .get(&self.hasher.hash_one(uid))
            .is_some_and(|evicted| *evicted >= seq)
    }

    /// tombstone 溢出后，revision 不高于溢出点的快照无法区分已删除的 uid，只能等 owner 重发。
    pub(super) fn admits_snapshot(&self, revision: u64) -> bool {
        revision >= self.snapshot && revision > self.evicted_floor
    }

    /// 清理序号不高于 `revision` 的墓碑；`revision` 之后分配的快照在读取前已包含这些删除结果。
    pub(super) fn begin_snapshot(&mut self, revision: u64) {
        self.evicted.retain(|_, evicted| *evicted > revision);
    }

    pub(super) fn completed_snapshot(&self) -> u64 {
        self.snapshot
    }

    pub(super) fn complete_snapshot(&mut self, revision: u64) {
        self.begin_snapshot(revision);
        self.revision = self.revision.max(revision);
        self.snapshot = self.snapshot.max(revision);
    }
}

/// owner 换代时重置版本与 tombstone，各代分开计数。
pub(super) fn current_version(
    versions: &mut HashMap<NodeId, OwnerVersion>,
    node: NodeId,
    generation: u64,
) -> &mut OwnerVersion {
    let version = versions
        .entry(node)
        .or_insert_with(|| OwnerVersion::new(generation));
    if version.generation != generation {
        *version = OwnerVersion::new(generation);
    }
    version
}
