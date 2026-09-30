use crate::types::{NodeId, MAX_NODES};
use parking_lot::Mutex;
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

/// 每个 peer 在进程级槽位表里最多占用的槽数。一个慢 owner 只能耗尽自己的份额，
/// 发往其他 peer 的请求仍有槽位可用。
pub(super) struct PeerQuota {
    counts: Mutex<HashMap<NodeId, Arc<AtomicUsize>>>,
    limit: usize,
}

/// 随槽位一起 drop：无论槽位经结算、取消、超时还是整表清空移除，份额都同步归还。
pub(super) struct QuotaLease(Arc<AtomicUsize>);

impl PeerQuota {
    pub(super) fn new(limit: usize) -> Self {
        Self {
            counts: Mutex::new(HashMap::new()),
            limit,
        }
    }

    /// 调用方必须在表锁内调用：检查与占用之间没有别的 acquire，归还只做原子减。
    pub(super) fn try_acquire(&self, peer: NodeId) -> Option<QuotaLease> {
        let mut counts = self.counts.lock();
        if counts.len() > MAX_NODES * 2 {
            counts.retain(|_, count| Arc::strong_count(count) > 1);
        }
        let count = counts.entry(peer).or_default();
        if count.load(Ordering::Acquire) >= self.limit {
            return None;
        }
        count.fetch_add(1, Ordering::AcqRel);
        Some(QuotaLease(count.clone()))
    }

    #[cfg(test)]
    pub(super) fn used(&self, peer: NodeId) -> usize {
        self.counts
            .lock()
            .get(&peer)
            .map_or(0, |count| count.load(Ordering::Acquire))
    }
}

impl Drop for QuotaLease {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}
