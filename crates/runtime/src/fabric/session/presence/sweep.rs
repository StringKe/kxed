use super::PresenceTable;
use crate::fabric::types::NodeId;

/// snapshot 收尾的清扫在调用方的批次之间推进，避免 owner route 规模阻塞 session reader。
pub(super) struct OwnerSweep {
    node: NodeId,
    revision: u64,
    remaining: Vec<crate::fabric::types::Uid>,
}

impl PresenceTable {
    /// 登记一次待清扫的 owner snapshot；同一 owner 只保留最新 revision。
    pub fn defer_owner_sync(&self, node: NodeId, revision: u64) {
        let mut pending = self.pending_sweeps.lock();
        let slot = pending.entry(node).or_insert(revision);
        *slot = (*slot).max(revision);
    }

    /// 推进最多 budget 条待清扫 route，返回是否仍有剩余，让调用方在批次之间让出 executor。
    pub fn sweep_owner_sync(&self, budget: usize) -> bool {
        let mut active = self.active_sweep.lock();
        if active.is_none() {
            *active = self.take_pending_sweep();
        }
        let Some(sweep) = active.as_mut() else {
            return false;
        };
        for _ in 0..budget.max(1) {
            let Some(uid) = sweep.remaining.pop() else {
                break;
            };
            self.drop_stale_route(&uid, sweep.node, sweep.revision);
        }
        if sweep.remaining.is_empty() {
            *active = None;
        }
        active.is_some() || !self.pending_sweeps.lock().is_empty()
    }

    /// 删除某个 owner 的 stale route，但不删除并发的更新状态。
    pub fn finish_owner_sync(&self, node: NodeId, revision: u64) {
        self.defer_owner_sync(node, revision);
        while self.sweep_owner_sync(usize::MAX) {}
    }

    fn take_pending_sweep(&self) -> Option<OwnerSweep> {
        let mut pending = self.pending_sweeps.lock();
        let node = *pending.keys().next()?;
        let revision = pending.remove(&node)?;
        drop(pending);
        Some(OwnerSweep {
            node,
            revision,
            remaining: self.owner_uids(node),
        })
    }

    fn drop_stale_route(&self, uid: &crate::fabric::types::Uid, node: NodeId, revision: u64) {
        let mut shard = self.shard(uid).write();
        let stale = shard.get(uid).is_some_and(|state| {
            state.entry.node == node
                && state.sync_revision < revision
                && state.entry.seq <= revision
        });
        // index_remove 必须留在 entry 写锁内，与 put/evict 同序：先放锁会让并发 put 重建的 entry 被这次 sweep 从 owner 索引摘掉，evict_node 之后再也找不到它。
        if stale {
            shard.remove(uid);
            self.index_remove(uid, node);
        }
    }
}
