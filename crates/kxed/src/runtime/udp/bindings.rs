pub(crate) const UDP_BINDING_SHARDS: usize = 64;
pub(crate) const UDP_EXPIRY_BATCH: usize = 64;
/// 绑定按（监听序号，来源地址）区分：同一来源地址可以分别与两个监听通信。
pub(crate) type UdpPeer = (u16, SocketAddr);
type UdpBindingShard = Mutex<HashMap<UdpPeer, UdpBinding>>;

pub(crate) struct UdpBinding {
    pub(in crate::runtime) uid: Uid,
    pub(in crate::runtime) id: ConnId,
    pub(in crate::runtime) last_seen: Instant,
    pub(in crate::runtime) terminated: Arc<AtomicBool>,
}

impl UdpBinding {
    /// 单登录抢占只关闭 sink，不摘 binding；已终止的 binding 不能再被续期或视为同一登录。
    pub(in crate::runtime) fn is_terminated(&self) -> bool {
        self.terminated.load(Ordering::Acquire)
    }
}

pub(crate) struct UdpBindingRegistry {
    pub(in crate::runtime) open: AtomicBool,
    pub(in crate::runtime) lifecycle: RwLock<()>,
    pub(in crate::runtime) shards: Box<[UdpBindingShard]>,
    hash: std::collections::hash_map::RandomState,
    pub(in crate::runtime) count: BindingCount,
    pub(in crate::runtime) capacity_rejects: std::sync::atomic::AtomicU64,
    pub(in crate::runtime) closed_rejects: std::sync::atomic::AtomicU64,
    pub(in crate::runtime) too_large_rejects: std::sync::atomic::AtomicU64,
}

impl UdpBindingRegistry {
    pub(in crate::runtime) fn new(capacity: usize) -> Self {
        Self {
            open: AtomicBool::new(true),
            lifecycle: RwLock::new(()),
            shards: (0..UDP_BINDING_SHARDS)
                .map(|_| Mutex::new(HashMap::new()))
                .collect(),
            hash: std::collections::hash_map::RandomState::new(),
            count: BindingCount::new(capacity),
            capacity_rejects: std::sync::atomic::AtomicU64::new(0),
            closed_rejects: std::sync::atomic::AtomicU64::new(0),
            too_large_rejects: std::sync::atomic::AtomicU64::new(0),
        }
    }

    fn shard_index(&self, peer: &UdpPeer) -> usize {
        self.hash.hash_one(peer) as usize % self.shards.len()
    }

    pub(in crate::runtime) fn shard(&self, peer: &UdpPeer) -> &UdpBindingShard {
        &self.shards[self.shard_index(peer)]
    }

    pub(in crate::runtime) fn try_reserve_new(&self) -> bool {
        self.count.try_reserve()
    }

    pub(in crate::runtime) fn release(&self, removed: usize) {
        self.count.release(removed);
    }

    pub(in crate::runtime) fn count(&self) -> usize {
        self.count.get()
    }

    pub(in crate::runtime) fn record_capacity_reject(&self) {
        self.capacity_rejects.fetch_add(1, Ordering::Relaxed);
    }

    pub(in crate::runtime) fn record_closed_reject(&self) {
        self.closed_rejects.fetch_add(1, Ordering::Relaxed);
    }

    pub(in crate::runtime) fn record_too_large_reject(&self) {
        self.too_large_rejects.fetch_add(1, Ordering::Relaxed);
    }

    #[cfg(test)]
    pub(crate) fn is_empty(&self) -> bool {
        self.count() == 0
    }
}

/// 绑定名额：预留只在未满时加一，释放饱和扣减，停机时整体取走。
pub(in crate::runtime) struct BindingCount {
    capacity: usize,
    count: AtomicUsize,
}

impl BindingCount {
    pub(in crate::runtime) fn new(capacity: usize) -> Self {
        Self {
            capacity,
            count: AtomicUsize::new(0),
        }
    }

    pub(in crate::runtime) fn try_reserve(&self) -> bool {
        let mut count = self.count.load(Ordering::Acquire);
        while count < self.capacity {
            match self.count.compare_exchange_weak(
                count,
                count + 1,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => return true,
                Err(observed) => count = observed,
            }
        }
        false
    }

    pub(in crate::runtime) fn release(&self, removed: usize) {
        if removed == 0 {
            return;
        }
        let mut count = self.count.load(Ordering::Acquire);
        while let Err(observed) = self.count.compare_exchange_weak(
            count,
            count.saturating_sub(removed),
            Ordering::AcqRel,
            Ordering::Acquire,
        ) {
            count = observed;
        }
    }

    pub(in crate::runtime) fn get(&self) -> usize {
        self.count.load(Ordering::Acquire)
    }

    /// 清空并返回取走的名额数。
    pub(in crate::runtime) fn take(&self) -> usize {
        self.count.swap(0, Ordering::AcqRel)
    }
}

use crate::sync::atomic::{AtomicUsize, Ordering};
use kxed_runtime::fabric::ConnId;
use kxed_runtime::fabric::Uid;
use parking_lot::{Mutex, RwLock};
use std::collections::HashMap;
use std::hash::BuildHasher;
use std::net::SocketAddr;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Instant;

#[cfg(all(test, kxed_loom))]
mod loom_model {
    use super::BindingCount;
    use loom::sync::Arc;
    use loom::thread;

    /// 满额后并发预留一律拒绝：名额计数不会因为两个线程同时看到同一先前读数而超额。
    #[test]
    fn concurrent_reservations_never_exceed_the_capacity() {
        loom::model(|| {
            let count = Arc::new(BindingCount::new(2));
            let workers: Vec<_> = (0..3)
                .map(|_| {
                    let count = count.clone();
                    thread::spawn(move || {
                        let granted = count.try_reserve();
                        assert!(count.get() <= 2);
                        granted
                    })
                })
                .collect();
            let granted = workers
                .into_iter()
                .map(|worker| worker.join().unwrap())
                .filter(|granted| *granted)
                .count();
            assert_eq!(granted, 2);
            assert_eq!(count.get(), 2);
        });
    }
}
