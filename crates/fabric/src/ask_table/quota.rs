use crate::types::{NodeId, MAX_NODES};
use parking_lot::RwLock;
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

/// 每个 peer 在进程级槽位表里最多占用的槽数。一个慢 owner 只能耗尽自己的份额，
/// 发往其他 peer 的请求仍有槽位可用。
pub(super) struct PeerQuota {
    counts: RwLock<HashMap<NodeId, Arc<AtomicUsize>>>,
    limit: usize,
}

/// 随槽位一起 drop：无论槽位经结算、取消、超时还是整表清空移除，份额都同步归还。
pub(super) struct QuotaLease(Arc<AtomicUsize>);

impl PeerQuota {
    pub(super) fn new(limit: usize) -> Self {
        Self {
            counts: RwLock::new(HashMap::new()),
            limit,
        }
    }

    /// 已知 peer 只取读锁并以 CAS 占用份额，各分片上的并发登记不互相串行。
    pub(super) fn try_acquire(&self, peer: NodeId) -> Option<QuotaLease> {
        if let Some(count) = self.counts.read().get(&peer) {
            return self.lease(count);
        }
        let mut counts = self.counts.write();
        if counts.len() > MAX_NODES * 2 {
            counts.retain(|_, count| Arc::strong_count(count) > 1);
        }
        self.lease(counts.entry(peer).or_default())
    }

    fn lease(&self, count: &Arc<AtomicUsize>) -> Option<QuotaLease> {
        count
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |used| {
                (used < self.limit).then_some(used + 1)
            })
            .ok()
            .map(|_| QuotaLease(count.clone()))
    }

    #[cfg(test)]
    pub(super) fn used(&self, peer: NodeId) -> usize {
        self.counts
            .read()
            .get(&peer)
            .map_or(0, |count| count.load(Ordering::Acquire))
    }
}

impl Drop for QuotaLease {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}
