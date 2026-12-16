use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::types::{SlotLeaseError, SlotLeaseFuture, SlotLeaseStore};

#[derive(Clone)]
struct TimedEntry {
    holder: String,
    expires_at: Instant,
}

#[derive(Default)]
struct State {
    epochs: HashMap<(String, u16), u64>,
    slots: HashMap<(String, u16), TimedEntry>,
    nodes: HashMap<String, HashSet<String>>,
    heartbeats: HashMap<(String, String), Instant>,
    takeovers: HashMap<(String, String), TimedEntry>,
    fail_renew: bool,
}

/// 进程内内存版 [`SlotLeaseStore`]，供单进程或测试模拟多节点抢槽、过期与接管。
#[derive(Clone, Default)]
pub struct MemorySlotLeaseStore {
    state: Arc<Mutex<State>>,
}

impl MemorySlotLeaseStore {
    pub fn new() -> Self {
        Self::default()
    }

    /// 测试辅助：注入续约失败故障以验证本地 `local_deadline` 提前主动断连。
    #[cfg(test)]
    pub(crate) fn set_fail_renew(&self, fail: bool) {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .fail_renew = fail;
    }

    fn sweep(state: &mut State, now: Instant) {
        state.slots.retain(|_, entry| entry.expires_at > now);
        state.heartbeats.retain(|_, expires_at| *expires_at > now);
        state.takeovers.retain(|_, entry| entry.expires_at > now);
    }
}

impl SlotLeaseStore for MemorySlotLeaseStore {
    fn next_epoch<'a>(&'a self, pool: &'a str, slot: u16) -> SlotLeaseFuture<'a, u64> {
        let pool = pool.to_owned();
        Box::pin(async move {
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let next = state.epochs.entry((pool, slot)).or_insert(0);
            *next = next.saturating_add(1);
            Ok(*next)
        })
    }

    fn acquire_slot<'a>(
        &'a self,
        pool: &'a str,
        slot: u16,
        holder: &'a str,
        ttl: Duration,
    ) -> SlotLeaseFuture<'a, bool> {
        let pool = pool.to_owned();
        let holder = holder.to_owned();
        Box::pin(async move {
            let now = Instant::now();
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            Self::sweep(&mut state, now);
            let key = (pool, slot);
            if state.slots.contains_key(&key) {
                return Ok(false);
            }
            state.slots.insert(
                key,
                TimedEntry {
                    holder,
                    expires_at: now + ttl,
                },
            );
            Ok(true)
        })
    }

    fn renew_slot<'a>(
        &'a self,
        pool: &'a str,
        slot: u16,
        holder: &'a str,
        ttl: Duration,
    ) -> SlotLeaseFuture<'a, bool> {
        let pool = pool.to_owned();
        let holder = holder.to_owned();
        Box::pin(async move {
            let now = Instant::now();
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if state.fail_renew {
                return Err(SlotLeaseError::Store("injected renew failure".to_owned()));
            }
            Self::sweep(&mut state, now);
            let Some(entry) = state.slots.get_mut(&(pool, slot)) else {
                return Ok(false);
            };
            if entry.holder != holder {
                return Ok(false);
            }
            entry.expires_at = now + ttl;
            Ok(true)
        })
    }

    fn release_slot<'a>(
        &'a self,
        pool: &'a str,
        slot: u16,
        holder: &'a str,
    ) -> SlotLeaseFuture<'a, bool> {
        let pool = pool.to_owned();
        let holder = holder.to_owned();
        Box::pin(async move {
            let now = Instant::now();
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            Self::sweep(&mut state, now);
            let key = (pool, slot);
            if state.slots.get(&key).is_some_and(|e| e.holder == holder) {
                state.slots.remove(&key);
                return Ok(true);
            }
            Ok(false)
        })
    }

    fn slot_holder<'a>(&'a self, pool: &'a str, slot: u16) -> SlotLeaseFuture<'a, Option<String>> {
        let pool = pool.to_owned();
        Box::pin(async move {
            let now = Instant::now();
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            Self::sweep(&mut state, now);
            Ok(state.slots.get(&(pool, slot)).map(|e| e.holder.clone()))
        })
    }

    fn register_node<'a>(&'a self, pool: &'a str, node_id: &'a str) -> SlotLeaseFuture<'a, ()> {
        let pool = pool.to_owned();
        let node_id = node_id.to_owned();
        Box::pin(async move {
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            state.nodes.entry(pool).or_default().insert(node_id);
            Ok(())
        })
    }

    fn heartbeat_node<'a>(
        &'a self,
        pool: &'a str,
        node_id: &'a str,
        ttl: Duration,
    ) -> SlotLeaseFuture<'a, ()> {
        let pool = pool.to_owned();
        let node_id = node_id.to_owned();
        Box::pin(async move {
            let now = Instant::now();
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            state
                .nodes
                .entry(pool.clone())
                .or_default()
                .insert(node_id.clone());
            state.heartbeats.insert((pool, node_id), now + ttl);
            Ok(())
        })
    }

    fn list_nodes<'a>(&'a self, pool: &'a str) -> SlotLeaseFuture<'a, Vec<String>> {
        let pool = pool.to_owned();
        Box::pin(async move {
            let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let mut nodes: Vec<String> = state
                .nodes
                .get(&pool)
                .into_iter()
                .flat_map(|set| set.iter().cloned())
                .collect();
            nodes.sort();
            Ok(nodes)
        })
    }

    fn is_node_alive<'a>(&'a self, pool: &'a str, node_id: &'a str) -> SlotLeaseFuture<'a, bool> {
        let pool = pool.to_owned();
        let node_id = node_id.to_owned();
        Box::pin(async move {
            let now = Instant::now();
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            Self::sweep(&mut state, now);
            Ok(state.heartbeats.contains_key(&(pool, node_id)))
        })
    }

    fn forget_node<'a>(&'a self, pool: &'a str, node_id: &'a str) -> SlotLeaseFuture<'a, ()> {
        let pool = pool.to_owned();
        let node_id = node_id.to_owned();
        Box::pin(async move {
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(nodes) = state.nodes.get_mut(&pool) {
                nodes.remove(&node_id);
            }
            state.heartbeats.remove(&(pool, node_id));
            Ok(())
        })
    }

    fn hold_takeover<'a>(
        &'a self,
        pool: &'a str,
        dead_node: &'a str,
        owner: &'a str,
        ttl: Duration,
    ) -> SlotLeaseFuture<'a, bool> {
        let pool = pool.to_owned();
        let dead_node = dead_node.to_owned();
        let owner = owner.to_owned();
        Box::pin(async move {
            let now = Instant::now();
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            Self::sweep(&mut state, now);
            let key = (pool, dead_node);
            match state.takeovers.get_mut(&key) {
                Some(entry) if entry.holder == owner => {
                    entry.expires_at = now + ttl;
                    Ok(true)
                }
                Some(_) => Ok(false),
                None => {
                    state.takeovers.insert(
                        key,
                        TimedEntry {
                            holder: owner,
                            expires_at: now + ttl,
                        },
                    );
                    Ok(true)
                }
            }
        })
    }

    fn release_takeover<'a>(
        &'a self,
        pool: &'a str,
        dead_node: &'a str,
        owner: &'a str,
    ) -> SlotLeaseFuture<'a, ()> {
        let pool = pool.to_owned();
        let dead_node = dead_node.to_owned();
        let owner = owner.to_owned();
        Box::pin(async move {
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let key = (pool, dead_node);
            if state.takeovers.get(&key).is_some_and(|e| e.holder == owner) {
                state.takeovers.remove(&key);
            }
            Ok(())
        })
    }
}
