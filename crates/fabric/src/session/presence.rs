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
}

const PRESENCE_SHARDS: usize = 64;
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
            None => {
                let (slot, bytes) = self.reserve_route(&uid)?;
                self.index_insert(&uid, node);
                entries.insert(
                    uid,
                    PresenceState {
                        entry: PresenceEntry { node, seq },
                        sync_revision: 0,
                        _slot: slot,
                        _bytes: bytes,
                    },
                );
            }
            Some(current) if route_wins(&current.entry, node, seq) => {
                let previous = current.entry.node;
                if previous != node {
                    self.index_insert(&uid, node);
                    current.sync_revision = 0;
                }
                current.entry = PresenceEntry { node, seq };
                if previous != node {
                    self.index_remove(&uid, previous);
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
            None => {
                let (slot, bytes) = self.reserve_route(&uid)?;
                self.index_insert(&uid, node);
                entries.insert(
                    uid,
                    PresenceState {
                        entry: PresenceEntry { node, seq },
                        sync_revision: revision,
                        _slot: slot,
                        _bytes: bytes,
                    },
                );
            }
            Some(current) if current.entry.node == node && current.entry.seq >= seq => {
                current.sync_revision = revision;
            }
            Some(current) if route_wins(&current.entry, node, seq) => {
                let previous = current.entry.node;
                if previous != node {
                    self.index_insert(&uid, node);
                }
                current.entry = PresenceEntry { node, seq };
                current.sync_revision = revision;
                if previous != node {
                    self.index_remove(&uid, previous);
                }
            }
            Some(_) => {}
        }
        Ok(())
    }

    /// 删除某个 owner 的 stale route，但不删除并发的更新状态。
    pub fn finish_owner_sync(&self, node: NodeId, revision: u64) {
        let candidates = self.owner_uids(node);
        for uid in candidates {
            let mut shard = self.shard(&uid).write();
            let stale = shard.get(&uid).is_some_and(|state| {
                state.entry.node == node
                    && state.sync_revision != revision
                    && state.entry.seq <= revision
            });
            if stale {
                shard.remove(&uid);
                self.index_remove(&uid, node);
            }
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
        let uids = self
            .owner_shard(dead)
            .write()
            .remove(&dead)
            .unwrap_or_default();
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
