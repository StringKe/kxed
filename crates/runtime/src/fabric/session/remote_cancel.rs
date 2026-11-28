use crate::fabric::metrics::Metrics;
use parking_lot::Mutex;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tokio::sync::Notify;

struct RemoteAskEntry {
    cancelled: AtomicBool,
    notify: Notify,
}

impl RemoteAskEntry {
    fn new() -> Self {
        Self {
            cancelled: AtomicBool::new(false),
            notify: Notify::new(),
        }
    }

    fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
        self.notify.notify_waiters();
    }

    async fn cancelled(&self) {
        let notified = self.notify.notified();
        tokio::pin!(notified);
        notified.as_mut().enable();
        if !self.cancelled.load(Ordering::Acquire) {
            notified.await;
        }
    }
}

pub(super) struct RemoteAskRegistry {
    pub(super) state: Mutex<RemoteAskState>,
    metrics: Arc<Metrics>,
}

/// tombstone 记插入序号，满载时逐出最早的一条：迟到 cancel 留下的过期条目先走，刚登记、仍在挡住队列中 Ask 的条目最后才会被挤掉。有序索引让逐出不在 reader 持锁路径上线性扫描。
#[derive(Default)]
pub(super) struct RemoteAskState {
    entries: HashMap<u128, Arc<RemoteAskEntry>>,
    pub(super) tombstones: HashMap<u128, u64>,
    tombstone_order: std::collections::BTreeMap<u64, u128>,
    next_tombstone: u64,
    finished: HashSet<u128>,
    finished_order: std::collections::VecDeque<u128>,
}

impl RemoteAskState {
    /// 发起方 corr 不重用：已结束的 corr 再收到 cancel 只能是迟到的，不需要 tombstone。
    fn record_finished(&mut self, corr: u128) {
        if self.finished_order.len() >= crate::fabric::types::ASK_SLOTS {
            if let Some(oldest) = self.finished_order.pop_front() {
                self.finished.remove(&oldest);
            }
        }
        if self.finished.insert(corr) {
            self.finished_order.push_back(corr);
        }
    }
}

pub(super) enum RemoteAskRegistration {
    Active(RemoteAskGuard),
    Cancelled,
    Rejected,
}

impl RemoteAskRegistry {
    pub(super) fn new(metrics: Arc<Metrics>) -> Self {
        Self {
            state: Mutex::new(RemoteAskState::default()),
            metrics,
        }
    }

    pub(super) fn register(self: &Arc<Self>, corr: u128) -> RemoteAskRegistration {
        let mut state = self.state.lock();
        if let Some(order) = state.tombstones.remove(&corr) {
            state.tombstone_order.remove(&order);
            return RemoteAskRegistration::Cancelled;
        }
        if state.entries.contains_key(&corr) {
            return RemoteAskRegistration::Rejected;
        }
        if state.entries.len() >= crate::fabric::types::ASK_SLOTS {
            // 被拒的 Ask 已以 Busy 结束，发起方超时后迟到的 cancel 不应再留下 tombstone。
            state.record_finished(corr);
            return RemoteAskRegistration::Rejected;
        }
        let entry = Arc::new(RemoteAskEntry::new());
        state.entries.insert(corr, entry.clone());
        self.metrics.remote_ask_started();
        RemoteAskRegistration::Active(RemoteAskGuard {
            registry: self.clone(),
            corr,
            entry,
        })
    }

    pub(super) fn cancel(&self, corr: u128) -> bool {
        let mut state = self.state.lock();
        let entry = state.entries.get(&corr).cloned();
        if let Some(entry) = entry {
            drop(state);
            entry.cancel();
            true
        } else {
            if !state.finished.contains(&corr) {
                self.insert_tombstone(&mut state, corr);
            }
            false
        }
    }

    fn insert_tombstone(&self, state: &mut RemoteAskState, corr: u128) {
        if state.tombstones.contains_key(&corr) {
            return;
        }
        if state.tombstones.len() >= crate::fabric::types::ASK_SLOTS {
            let (_, evicted) = state
                .tombstone_order
                .pop_first()
                .expect("full tombstone registry is non-empty");
            state.tombstones.remove(&evicted);
            self.metrics
                .ask_cancel_tombstone_evictions
                .fetch_add(1, Ordering::Relaxed);
        }
        let order = state.next_tombstone;
        state.next_tombstone += 1;
        state.tombstones.insert(corr, order);
        state.tombstone_order.insert(order, corr);
    }

    fn remove(&self, corr: u128, entry: &Arc<RemoteAskEntry>) {
        let mut state = self.state.lock();
        if state
            .entries
            .get(&corr)
            .is_some_and(|current| Arc::ptr_eq(current, entry))
        {
            state.entries.remove(&corr);
            state.record_finished(corr);
            self.metrics.remote_ask_finished();
        }
    }
}

pub(super) struct RemoteAskGuard {
    registry: Arc<RemoteAskRegistry>,
    corr: u128,
    entry: Arc<RemoteAskEntry>,
}

impl RemoteAskGuard {
    pub(super) async fn cancelled(&self) {
        self.entry.cancelled().await;
    }
}

impl Drop for RemoteAskGuard {
    fn drop(&mut self) {
        self.registry.remove(self.corr, &self.entry);
    }
}
