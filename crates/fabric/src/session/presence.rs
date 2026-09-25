use super::*;

type PresenceShard = RwLock<HashMap<crate::types::Uid, PresenceState>>;
type OwnerIndexShard = RwLock<HashMap<NodeId, HashSet<crate::types::Uid>>>;

pub struct PresenceTable {
    shards: Box<[PresenceShard]>,
    owners: Box<[OwnerIndexShard]>,
    hash: RandomState,
    route_slots: ByteBudget,
    uid_bytes: ByteBudget,
    admission_rejects: AtomicU64,
    pending_sweeps: Mutex<HashMap<NodeId, u64>>,
    active_sweep: Mutex<Option<OwnerSweep>>,
}

/// snapshot 收尾的清扫在调用方的批次之间推进，避免 owner route 规模阻塞 session reader。
struct OwnerSweep {
    node: NodeId,
    revision: u64,
    remaining: Vec<crate::types::Uid>,
}

const PRESENCE_SHARDS: usize = 64;
/// `evict_node` 复扫 owner 索引的轮数上界，防止并发 Put 把清理变成活锁。
const EVICT_NODE_ROUNDS: usize = 8;
pub const PRESENCE_ROUTE_CAPACITY: usize = 262_144;
pub const PRESENCE_UID_BYTES: usize = 64 * 1024 * 1024;

struct PresenceState {
    entry: PresenceEntry,
    sync_revision: u64,
    _slot: BytePermit,
    _bytes: BytePermit,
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
            route_slots: ByteBudget::new(PRESENCE_ROUTE_CAPACITY),
            uid_bytes: ByteBudget::new(PRESENCE_UID_BYTES),
            admission_rejects: AtomicU64::new(0),
            pending_sweeps: Mutex::new(HashMap::new()),
            active_sweep: Mutex::new(None),
        }
    }

    pub fn get(&self, uid: &crate::types::Uid) -> Option<PresenceEntry> {
        self.shard(uid)
            .read()
            .get(uid)
            .map(|state| state.entry.clone())
    }

    pub fn owners(&self, uid: &crate::types::Uid) -> Vec<PresenceEntry> {
        self.get(uid).into_iter().collect()
    }

    pub fn get_owner(&self, uid: &crate::types::Uid, node: NodeId) -> Option<PresenceEntry> {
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

    pub fn admission_rejects(&self) -> u64 {
        self.admission_rejects.load(Ordering::Relaxed)
    }

    pub fn put(&self, uid: crate::types::Uid, node: NodeId, seq: u64) -> Result<(), Reject> {
        let mut entries = self.shard(&uid).write();
        match entries.get_mut(&uid) {
            None => self.insert_route(&mut entries, &uid, PresenceEntry { node, seq }, 0)?,
            Some(current) if route_wins(&current.entry, node, seq) => {
                let previous = current.entry.node;
                current.entry = PresenceEntry { node, seq };
                if previous != node {
                    current.sync_revision = 0;
                    self.move_owner(&entries, &uid, previous, node);
                }
            }
            Some(_) => {}
        }
        Ok(())
    }

    pub fn evict(&self, uid: &crate::types::Uid, node: NodeId, seq: u64) -> bool {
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
        uid: crate::types::Uid,
        node: NodeId,
        seq: u64,
        revision: u64,
    ) -> Result<(), Reject> {
        let mut entries = self.shard(&uid).write();
        match entries.get_mut(&uid) {
            None => self.insert_route(&mut entries, &uid, PresenceEntry { node, seq }, revision)?,
            Some(current) if current.entry.node == node && current.entry.seq >= seq => {
                current.sync_revision = revision;
            }
            Some(current) if route_wins(&current.entry, node, seq) => {
                let previous = current.entry.node;
                current.entry = PresenceEntry { node, seq };
                current.sync_revision = revision;
                if previous != node {
                    self.move_owner(&entries, &uid, previous, node);
                }
            }
            Some(_) => {}
        }
        Ok(())
    }

    /// 表与 owner 索引保存 uid 的独立副本并共用这一份分配：来帧的 uid 是读缓冲切片，
    /// 直接保存会让一条 route 钉住整块缓冲，uid 字节预算就约束不了实际内存。
    fn insert_route(
        &self,
        entries: &mut HashMap<crate::types::Uid, PresenceState>,
        uid: &crate::types::Uid,
        entry: PresenceEntry,
        sync_revision: u64,
    ) -> Result<(), Reject> {
        let (slot, bytes) = self.reserve_route(uid)?;
        let uid = crate::types::Uid(Bytes::copy_from_slice(&uid.0));
        self.index_insert(&uid, entry.node);
        entries.insert(
            uid,
            PresenceState {
                entry,
                sync_revision,
                _slot: slot,
                _bytes: bytes,
            },
        );
        Ok(())
    }

    fn move_owner(
        &self,
        entries: &HashMap<crate::types::Uid, PresenceState>,
        uid: &crate::types::Uid,
        previous: NodeId,
        node: NodeId,
    ) {
        let Some((stored, _)) = entries.get_key_value(uid) else {
            return;
        };
        self.index_insert(stored, node);
        self.index_remove(uid, previous);
    }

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

    fn drop_stale_route(&self, uid: &crate::types::Uid, node: NodeId, revision: u64) {
        let mut shard = self.shard(uid).write();
        let stale = shard.get(uid).is_some_and(|state| {
            state.entry.node == node
                && state.sync_revision != revision
                && state.entry.seq <= revision
        });
        // index_remove 必须留在 entry 写锁内，与 put/evict 同序：先放锁会让并发 put
        // 重建的 entry 被这次 sweep 从 owner 索引摘掉，evict_node 之后再也找不到它。
        if stale {
            shard.remove(uid);
            self.index_remove(uid, node);
        }
    }

    pub fn owner_entries(&self, node: NodeId) -> Vec<(crate::types::Uid, u64)> {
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
        // 复扫直到索引为空。轮数有上界，否则持续到达的 Put 会把这里变成活锁；
        // 死节点不再发帧，在途 Put 一轮就能收敛，剩余残留交给下一次 evict。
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

    fn owner_uids(&self, node: NodeId) -> Vec<crate::types::Uid> {
        self.owner_shard(node)
            .read()
            .get(&node)
            .map(|uids| uids.iter().cloned().collect())
            .unwrap_or_default()
    }

    fn index_insert(&self, uid: &crate::types::Uid, node: NodeId) {
        self.owner_shard(node)
            .write()
            .entry(node)
            .or_default()
            .insert(uid.clone());
    }

    fn index_remove(&self, uid: &crate::types::Uid, node: NodeId) {
        let mut owners = self.owner_shard(node).write();
        let empty = owners.get_mut(&node).is_some_and(|uids| {
            uids.remove(uid);
            uids.is_empty()
        });
        if empty {
            owners.remove(&node);
        }
    }

    fn shard(&self, uid: &crate::types::Uid) -> &PresenceShard {
        let index = self.hash.hash_one(uid) as usize % self.shards.len();
        &self.shards[index]
    }

    fn owner_shard(&self, node: NodeId) -> &OwnerIndexShard {
        let index = self.hash.hash_one(node) as usize % self.owners.len();
        &self.owners[index]
    }

    fn reserve_route(&self, uid: &crate::types::Uid) -> Result<(BytePermit, BytePermit), Reject> {
        let Some(slot) = self.route_slots.try_acquire(1) else {
            self.admission_rejects.fetch_add(1, Ordering::Relaxed);
            return Err(Reject::Busy);
        };
        let Some(bytes) = self.uid_bytes.try_acquire(uid.0.len()) else {
            self.admission_rejects.fetch_add(1, Ordering::Relaxed);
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
