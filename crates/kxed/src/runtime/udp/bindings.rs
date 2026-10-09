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
    capacity: usize,
    pub(in crate::runtime) count: std::sync::atomic::AtomicUsize,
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
            capacity,
            count: std::sync::atomic::AtomicUsize::new(0),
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
        self.count
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |count| {
                (count < self.capacity).then_some(count + 1)
            })
            .is_ok()
    }

    pub(in crate::runtime) fn release(&self, removed: usize) {
        if removed == 0 {
            return;
        }
        let _ = self
            .count
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |count| {
                Some(count.saturating_sub(removed))
            });
    }

    pub(in crate::runtime) fn count(&self) -> usize {
        self.count.load(Ordering::Acquire)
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
use kxed_fabric::ConnId;
use kxed_fabric::Uid;
use parking_lot::{Mutex, RwLock};
use std::collections::HashMap;
use std::hash::BuildHasher;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Instant;
