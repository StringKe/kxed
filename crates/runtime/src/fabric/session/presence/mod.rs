mod sweep;

use crate::fabric::budget::{LeaseBudget, LeasePermit};
use crate::fabric::handle::NoRouteConfirmations;
use crate::fabric::types::{NodeId, Reject};
use bytes::Bytes;
use parking_lot::{Mutex, RwLock};
use std::collections::{hash_map::RandomState, HashMap, HashSet};
use std::hash::BuildHasher;
use std::sync::atomic::{AtomicU64, Ordering};
use sweep::OwnerSweep;

type PresenceShard = RwLock<HashMap<crate::fabric::types::Uid, PresenceState>>;
type OwnerIndexShard = RwLock<HashMap<NodeId, HashSet<crate::fabric::types::Uid>>>;

pub struct PresenceTable {
    shards: Box<[PresenceShard]>,
    owners: Box<[OwnerIndexShard]>,
    hash: RandomState,
    route_slots: LeaseBudget,
    uid_bytes: LeaseBudget,
    admission_reject_total: AtomicU64,
    pending_sweeps: Mutex<HashMap<NodeId, u64>>,
    active_sweep: Mutex<Option<OwnerSweep>>,
    no_route: NoRouteConfirmations,
}

const PRESENCE_SHARDS: usize = 64;
/// `evict_node` 复扫 owner 索引的轮数上界，防止并发 Put 把清理变成活锁。
const EVICT_NODE_ROUNDS: usize = 8;
pub const PRESENCE_ROUTE_CAPACITY: usize = 262_144;
pub const PRESENCE_UID_BYTES: usize = 64 * 1024 * 1024;

struct PresenceState {
    entry: PresenceEntry,
    generation: u64,
    sync_revision: u64,
    _slot: LeasePermit,
    _bytes: LeasePermit,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PresenceEntry {
    pub node: NodeId,
    pub seq: u64,
}

impl PresenceTable {
    pub fn new() -> Self {
        Self {
            shards: (0..PRESENCE_SHARDS)
                .map(|_| RwLock::new(HashMap::new()))
                .collect(),
            owners: (0..PRESENCE_SHARDS)
                .map(|_| RwLock::new(HashMap::new()))
                .collect(),
            hash: RandomState::new(),
            route_slots: LeaseBudget::new(PRESENCE_ROUTE_CAPACITY),
            uid_bytes: LeaseBudget::new(PRESENCE_UID_BYTES),
            admission_reject_total: AtomicU64::new(0),
            pending_sweeps: Mutex::new(HashMap::new()),
            active_sweep: Mutex::new(None),
            no_route: NoRouteConfirmations::default(),
        }
    }

    pub(crate) fn no_route_confirmations(&self) -> &NoRouteConfirmations {
        &self.no_route
    }

    pub fn get(&self, uid: &crate::fabric::types::Uid) -> Option<PresenceEntry> {
        self.shard(uid)
            .read()
            .get(uid)
            .map(|state| state.entry.clone())
    }

    pub fn owners(&self, uid: &crate::fabric::types::Uid) -> Vec<PresenceEntry> {
        self.get(uid).into_iter().collect()
    }

    pub fn get_owner(
        &self,
        uid: &crate::fabric::types::Uid,
        node: NodeId,
    ) -> Option<PresenceEntry> {
        self.get(uid).filter(|entry| entry.node == node)
    }

    pub fn len(&self) -> usize {
        self.shards.iter().map(|shard| shard.read().len()).sum()
    }

    pub fn is_empty(&self) -> bool {
        self.shards.iter().all(|shard| shard.read().is_empty())
    }

    pub fn uid_bytes(&self) -> usize {
        self.uid_bytes.used()
    }

    pub fn admission_reject_total(&self) -> u64 {
        self.admission_reject_total.load(Ordering::Relaxed)
    }

    /// `generation` 是写入这条 route 的 owner 进程代；同一 NodeId 换代时只按它驱逐前代。
    pub fn put(
        &self,
        uid: crate::fabric::types::Uid,
        node: NodeId,
        generation: u64,
        seq: u64,
    ) -> Result<(), Reject> {
        self.no_route.clear(&uid);
        let mut entries = self.shard(&uid).write();
        match entries.get_mut(&uid) {
            None => {
                let entry = PresenceEntry { node, seq };
                self.insert_route(&mut entries, &uid, entry, generation, 0)?
            }
            Some(current) if route_wins(&current.entry, node, seq) => {
                let previous = current.entry.node;
                current.entry = PresenceEntry { node, seq };
                current.generation = generation;
                if previous != node {
                    current.sync_revision = 0;
                    self.move_owner(&entries, &uid, previous, node);
                }
            }
            Some(_) => {}
        }
        Ok(())
    }

    pub fn evict(&self, uid: &crate::fabric::types::Uid, node: NodeId, seq: u64) -> bool {
        let mut entries = self.shard(uid).write();
        let matches = entries
            .get(uid)
            .is_some_and(|current| current.entry.node == node && seq >= current.entry.seq);
        if matches {
            entries.remove(uid);
            self.index_remove(uid, node);
        }
        matches
    }

    /// 合并 authoritative snapshot 中的一条 route，且不削弱 LWW。
    pub fn sync_owner_entry(
        &self,
        uid: crate::fabric::types::Uid,
        node: NodeId,
        generation: u64,
        seq: u64,
        revision: u64,
    ) -> Result<(), Reject> {
        self.no_route.clear(&uid);
        let mut entries = self.shard(&uid).write();
        match entries.get_mut(&uid) {
            None => {
                let entry = PresenceEntry { node, seq };
                self.insert_route(&mut entries, &uid, entry, generation, revision)?
            }
            Some(current) if current.entry.node == node && current.entry.seq >= seq => {
                current.generation = generation;
                current.sync_revision = revision;
            }
            Some(current) if route_wins(&current.entry, node, seq) => {
                let previous = current.entry.node;
                current.entry = PresenceEntry { node, seq };
                current.generation = generation;
                current.sync_revision = revision;
                if previous != node {
                    self.move_owner(&entries, &uid, previous, node);
                }
            }
            Some(_) => {}
        }
        Ok(())
    }

    /// 表与 owner 索引保存 uid 的独立副本并共用这一份分配：来帧的 uid 是读缓冲切片，直接保存会让一条 route 钉住整块缓冲，uid 字节预算就约束不了实际内存。
    fn insert_route(
        &self,
        entries: &mut HashMap<crate::fabric::types::Uid, PresenceState>,
        uid: &crate::fabric::types::Uid,
        entry: PresenceEntry,
        generation: u64,
        sync_revision: u64,
    ) -> Result<(), Reject> {
        let (slot, bytes) = self.reserve_route(uid)?;
        let uid = crate::fabric::types::Uid(Bytes::copy_from_slice(&uid.0));
        self.index_insert(&uid, entry.node);
        entries.insert(
            uid,
            PresenceState {
                entry,
                generation,
                sync_revision,
                _slot: slot,
                _bytes: bytes,
            },
        );
        Ok(())
    }

    fn move_owner(
        &self,
        entries: &HashMap<crate::fabric::types::Uid, PresenceState>,
        uid: &crate::fabric::types::Uid,
        previous: NodeId,
        node: NodeId,
    ) {
        let Some((stored, _)) = entries.get_key_value(uid) else {
            return;
        };
        self.index_insert(stored, node);
        self.index_remove(uid, previous);
    }

    /// 当前指向该 owner 的 canonical route 条数，也就是它下一份 snapshot 声明的 count。
    pub fn owner_count(&self, node: NodeId) -> usize {
        self.owner_shard(node)
            .read()
            .get(&node)
            .map_or(0, HashSet::len)
    }

    pub fn owner_entries(&self, node: NodeId) -> Vec<(crate::fabric::types::Uid, u64)> {
        self.owner_uids(node)
            .into_iter()
            .filter_map(|uid| {
                let seq = self
                    .shard(&uid)
                    .read()
                    .get(&uid)
                    .filter(|state| state.entry.node == node)
                    .map(|state| state.entry.seq)?;
                Some((uid, seq))
            })
            .collect()
    }

    pub fn evict_node(&self, dead: NodeId) {
        self.pending_sweeps.lock().remove(&dead);
        // 取索引集合时不持 entry 锁，并发 put 可以在两步之间重建索引项；
        // 复扫轮数设上界以免持续到达的 Put 造成活锁；已判死节点的在途 Put 单次扫描即可收敛，残余项由后续 evict 回收。
        for _ in 0..EVICT_NODE_ROUNDS {
            let uids = self
                .owner_shard(dead)
                .write()
                .remove(&dead)
                .unwrap_or_default();
            if uids.is_empty() {
                break;
            }
            for uid in uids {
                let mut shard = self.shard(&uid).write();
                if shard
                    .get(&uid)
                    .is_some_and(|state| state.entry.node == dead)
                {
                    shard.remove(&uid);
                }
            }
        }
    }

    /// 同一 NodeId 换代后，新一代的 Put 可能在驱逐之前就已写入，按 NodeId 整删会把它一起删掉。
    pub fn evict_generation(&self, node: NodeId, generation: u64) {
        for uid in self.owner_uids(node) {
            let mut shard = self.shard(&uid).write();
            if shard
                .get(&uid)
                .is_some_and(|state| state.entry.node == node && state.generation == generation)
            {
                shard.remove(&uid);
                self.index_remove(&uid, node);
            }
        }
    }

    fn owner_uids(&self, node: NodeId) -> Vec<crate::fabric::types::Uid> {
        self.owner_shard(node)
            .read()
            .get(&node)
            .map(|uids| uids.iter().cloned().collect())
            .unwrap_or_default()
    }

    fn index_insert(&self, uid: &crate::fabric::types::Uid, node: NodeId) {
        self.owner_shard(node)
            .write()
            .entry(node)
            .or_default()
            .insert(uid.clone());
    }

    fn index_remove(&self, uid: &crate::fabric::types::Uid, node: NodeId) {
        let mut owners = self.owner_shard(node).write();
        let empty = owners.get_mut(&node).is_some_and(|uids| {
            uids.remove(uid);
            uids.is_empty()
        });
        if empty {
            owners.remove(&node);
        }
    }

    fn shard(&self, uid: &crate::fabric::types::Uid) -> &PresenceShard {
        let index = self.hash.hash_one(uid) as usize % self.shards.len();
        &self.shards[index]
    }

    fn owner_shard(&self, node: NodeId) -> &OwnerIndexShard {
        let index = self.hash.hash_one(node) as usize % self.owners.len();
        &self.owners[index]
    }

    fn reserve_route(
        &self,
        uid: &crate::fabric::types::Uid,
    ) -> Result<(LeasePermit, LeasePermit), Reject> {
        let Some(slot) = self.route_slots.try_acquire(1) else {
            self.admission_reject_total.fetch_add(1, Ordering::Relaxed);
            return Err(Reject::Busy);
        };
        let Some(bytes) = self.uid_bytes.try_acquire(uid.0.len()) else {
            self.admission_reject_total.fetch_add(1, Ordering::Relaxed);
            return Err(Reject::Busy);
        };
        Ok((slot, bytes))
    }
}

fn route_wins(current: &PresenceEntry, node: NodeId, seq: u64) -> bool {
    seq > current.seq || (seq == current.seq && node < current.node)
}

impl Default for PresenceTable {
    fn default() -> Self {
        Self::new()
    }
}
