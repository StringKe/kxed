use std::collections::BTreeSet;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::sync::watch;
use tokio::time::Instant;

use crate::redis::RedisPool;

use super::memory::MemorySlotLeaseStore;
use super::redis_store::RedisSlotLeaseStore;
use super::types::{
    SlotLease, SlotLeaseError, SlotLeaseOptions, SlotLeaseReleaseReason, SlotLeaseStore,
    SlotPoolHeartbeat,
};

struct Inner {
    pool_name: String,
    node_id: String,
    slot_count: u16,
    options: SlotLeaseOptions,
    store: Arc<dyn SlotLeaseStore>,
    alive_nodes: AtomicUsize,
    held_slots: Mutex<BTreeSet<u16>>,
}

/// 分布式固定槽位公平分片租约池句柄。
#[derive(Clone)]
pub struct SlotLeasePool {
    inner: Arc<Inner>,
}

impl SlotLeasePool {
    pub fn new(
        pool_name: impl Into<String>,
        node_id: impl Into<String>,
        slot_count: u16,
        store: Arc<dyn SlotLeaseStore>,
        options: SlotLeaseOptions,
    ) -> Result<Self, SlotLeaseError> {
        options.validate()?;
        let pool_name = pool_name.into();
        let node_id = node_id.into();
        if pool_name.trim().is_empty() {
            return Err(SlotLeaseError::InvalidConfig(
                "pool_name must not be empty".to_owned(),
            ));
        }
        if node_id.trim().is_empty() {
            return Err(SlotLeaseError::InvalidConfig(
                "node_id must not be empty".to_owned(),
            ));
        }
        if slot_count == 0 {
            return Err(SlotLeaseError::InvalidConfig(
                "slot_count must be greater than zero".to_owned(),
            ));
        }
        Ok(Self {
            inner: Arc::new(Inner {
                pool_name,
                node_id,
                slot_count,
                options,
                store,
                alive_nodes: AtomicUsize::new(1),
                held_slots: Mutex::new(BTreeSet::new()),
            }),
        })
    }

    pub fn redis(
        pool_name: impl Into<String>,
        node_id: impl Into<String>,
        slot_count: u16,
        pool: Arc<RedisPool>,
        options: SlotLeaseOptions,
    ) -> Result<Self, SlotLeaseError> {
        let store = Arc::new(RedisSlotLeaseStore::new(pool, options.key_prefix.clone()));
        Self::new(pool_name, node_id, slot_count, store, options)
    }

    pub fn memory(
        pool_name: impl Into<String>,
        node_id: impl Into<String>,
        slot_count: u16,
        store: MemorySlotLeaseStore,
        options: SlotLeaseOptions,
    ) -> Result<Self, SlotLeaseError> {
        Self::new(pool_name, node_id, slot_count, Arc::new(store), options)
    }

    pub fn pool_name(&self) -> &str {
        &self.inner.pool_name
    }

    pub fn node_id(&self) -> &str {
        &self.inner.node_id
    }

    pub fn slot_count(&self) -> u16 {
        self.inner.slot_count
    }

    pub fn options(&self) -> &SlotLeaseOptions {
        &self.inner.options
    }

    pub fn rebalance_pause(&self) -> Duration {
        self.inner.options.rebalance_pause
    }

    pub fn alive_nodes(&self) -> usize {
        self.inner.alive_nodes.load(Ordering::Relaxed).max(1)
    }

    /// `ceil(slot_count / alive_nodes)` 公平上限，至少为 1。
    pub fn fair_share(&self) -> usize {
        usize::from(self.inner.slot_count).div_ceil(self.alive_nodes())
    }

    pub fn held_slot_count(&self) -> usize {
        self.inner
            .held_slots
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .len()
    }

    pub fn held_slots(&self) -> Vec<u16> {
        self.inner
            .held_slots
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .copied()
            .collect()
    }

    /// 刷新本节点心跳并扫描同池节点存活状态，返回在线节点数与死节点列表。
    pub async fn heartbeat_and_discover(&self) -> Result<SlotPoolHeartbeat, SlotLeaseError> {
        let pool = &self.inner.pool_name;
        let me = &self.inner.node_id;
        self.inner
            .store
            .heartbeat_node(pool, me, self.inner.options.node_ttl)
            .await?;

        let mut alive = 1_usize;
        let mut dead_nodes = Vec::new();
        for node in self.inner.store.list_nodes(pool).await? {
            if node == *me {
                continue;
            }
            if self.inner.store.is_node_alive(pool, &node).await? {
                alive += 1;
            } else {
                dead_nodes.push(node);
            }
        }
        self.inner.alive_nodes.store(alive, Ordering::Relaxed);
        Ok(SlotPoolHeartbeat {
            alive_nodes: alive,
            dead_nodes,
        })
    }

    /// 尝试抢占指定槽位：受 `fair_share()` 上限约束，先递增 `epoch` 再原子 `SET NX PX`。
    pub async fn try_acquire(&self, slot: u16) -> Result<Option<SlotLease>, SlotLeaseError> {
        if slot >= self.inner.slot_count {
            return Err(SlotLeaseError::InvalidConfig(format!(
                "slot {slot} out of range 0..{}",
                self.inner.slot_count
            )));
        }
        if self.held_slot_count() >= self.fair_share() {
            return Ok(None);
        }
        if self
            .inner
            .store
            .slot_holder(&self.inner.pool_name, slot)
            .await?
            .is_some()
        {
            return Ok(None);
        }
        let epoch = self
            .inner
            .store
            .next_epoch(&self.inner.pool_name, slot)
            .await?;
        let lease = SlotLease::new(&self.inner.pool_name, slot, &self.inner.node_id, epoch);
        let acquired = self
            .inner
            .store
            .acquire_slot(
                &self.inner.pool_name,
                slot,
                &lease.holder,
                self.inner.options.lease_duration,
            )
            .await?;
        if !acquired {
            return Ok(None);
        }
        self.inner
            .held_slots
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(slot);
        Ok(Some(lease))
    }

    /// 顺序尝试抢占任一空闲槽位。
    pub async fn try_acquire_any(&self) -> Result<Option<SlotLease>, SlotLeaseError> {
        if self.held_slot_count() >= self.fair_share() {
            return Ok(None);
        }
        for slot in 0..self.inner.slot_count {
            if let Some(lease) = self.try_acquire(slot).await? {
                return Ok(Some(lease));
            }
        }
        Ok(None)
    }

    /// 持续续约直至租约丢失、本地提前过期、超出公平上限需让出或外部取消。
    pub async fn maintain_until_lost(
        &self,
        lease: &SlotLease,
        cancel: &mut watch::Receiver<bool>,
    ) -> SlotLeaseReleaseReason {
        let mut ticker = tokio::time::interval(self.inner.options.renew_interval);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut renewed_at = Instant::now();

        loop {
            tokio::select! {
                _ = wait_cancelled(cancel) => return SlotLeaseReleaseReason::Closed,
                _ = ticker.tick() => {
                    match self.inner.store.renew_slot(
                        &self.inner.pool_name,
                        lease.slot,
                        &lease.holder,
                        self.inner.options.lease_duration,
                    ).await {
                        Ok(true) => renewed_at = Instant::now(),
                        Ok(false) => return SlotLeaseReleaseReason::LeaseLost,
                        Err(error) => {
                            tracing::warn!(
                                error = %error,
                                pool = %self.inner.pool_name,
                                slot = lease.slot,
                                "slot lease renew failed"
                            );
                        }
                    }
                    if renewed_at.elapsed() >= self.inner.options.local_deadline {
                        return SlotLeaseReleaseReason::LeaseLost;
                    }
                    if self.should_rebalance_slot(lease.slot) {
                        return SlotLeaseReleaseReason::Rebalance;
                    }
                }
            }
        }
    }

    /// 释放已持有的槽位租约（仅校验 `holder == node_id:epoch` 一致时删除）。
    pub async fn release(&self, lease: &SlotLease) -> Result<(), SlotLeaseError> {
        self.inner
            .held_slots
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&lease.slot);
        let _ = self
            .inner
            .store
            .release_slot(&self.inner.pool_name, lease.slot, &lease.holder)
            .await?;
        Ok(())
    }

    /// 抢占或续约死节点的互斥接管租约，避免多节点并发接管同一死节点。
    pub async fn hold_takeover(&self, dead_node: &str) -> Result<bool, SlotLeaseError> {
        self.inner
            .store
            .hold_takeover(
                &self.inner.pool_name,
                dead_node,
                &self.inner.node_id,
                self.inner.options.takeover_ttl,
            )
            .await
    }

    /// 死节点收尾接管完成后，将其从节点表注销并释放接管互斥租约。
    pub async fn complete_takeover(&self, dead_node: &str) -> Result<(), SlotLeaseError> {
        self.inner
            .store
            .forget_node(&self.inner.pool_name, dead_node)
            .await?;
        self.inner
            .store
            .release_takeover(&self.inner.pool_name, dead_node, &self.inner.node_id)
            .await
    }

    fn should_rebalance_slot(&self, slot: u16) -> bool {
        let held = self
            .inner
            .held_slots
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let highest = held.iter().next_back().copied();
        held.len() > self.fair_share() && highest == Some(slot)
    }
}

async fn wait_cancelled(cancel: &mut watch::Receiver<bool>) {
    while !*cancel.borrow() {
        if cancel.changed().await.is_err() {
            break;
        }
    }
}
