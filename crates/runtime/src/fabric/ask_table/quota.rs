use crate::fabric::budget::{LeaseBudget, LeasePermit};
use crate::fabric::sync::RwLock;
use crate::fabric::types::{NodeId, MAX_NODES};
use std::collections::HashMap;

/// 每个 peer 在进程级槽位表里最多占用的槽数。一个慢 owner 只能耗尽自己的份额，发往其他 peer 的请求仍有槽位可用。
pub(super) struct PeerQuota {
    counts: RwLock<HashMap<NodeId, LeaseBudget>>,
    limit: usize,
}

impl PeerQuota {
    pub(super) fn new(limit: usize) -> Self {
        Self {
            counts: RwLock::new(HashMap::new()),
            limit,
        }
    }

    /// 已知 peer 只取读锁并以 CAS 占用份额，各分片上的并发登记不互相串行。
    /// 只有份额仍在的条目保留：没有在途租约的 peer 条目在写锁里被清掉。
    pub(super) fn try_acquire(&self, peer: NodeId) -> Option<LeasePermit> {
        if let Some(count) = self.counts.read().get(&peer) {
            return count.try_acquire(1);
        }
        let mut counts = self.counts.write();
        if counts.len() > MAX_NODES * 2 {
            counts.retain(|_, count| count.used() > 0);
        }
        counts
            .entry(peer)
            .or_insert_with(|| LeaseBudget::new(self.limit))
            .try_acquire(1)
    }

    #[cfg(test)]
    pub(super) fn used(&self, peer: NodeId) -> usize {
        self.counts.read().get(&peer).map_or(0, LeaseBudget::used)
    }
}

#[cfg(all(test, kxed_loom))]
mod loom_model {
    use super::PeerQuota;
    use crate::fabric::sync::atomic::{AtomicUsize, Ordering};
    use crate::fabric::types::NodeId;
    use loom::sync::Arc;
    use loom::thread;

    /// 同一个 peer 的三方并发取用：同时在手的份额不超过 limit，全部 drop 后份额归零。
    #[test]
    fn per_peer_quota_is_bounded_and_returns_on_drop() {
        loom::model(|| {
            let quota = Arc::new(PeerQuota::new(2));
            let held = Arc::new(AtomicUsize::new(0));
            let workers = [0; 3].map(|_| {
                let (quota, held) = (quota.clone(), held.clone());
                thread::spawn(move || {
                    let Some(lease) = quota.try_acquire(NodeId(1)) else {
                        return;
                    };
                    let live = held.fetch_add(1, Ordering::SeqCst) + 1;
                    assert!(live <= 2);
                    assert!(quota.used(NodeId(1)) <= 2);
                    thread::yield_now();
                    held.fetch_sub(1, Ordering::SeqCst);
                    drop(lease);
                })
            });
            for worker in workers {
                worker.join().unwrap();
            }
            assert_eq!(quota.used(NodeId(1)), 0);
        });
    }
}
