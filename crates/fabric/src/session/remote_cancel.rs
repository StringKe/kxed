use super::*;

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

#[derive(Default)]
pub(super) struct RemoteAskState {
    entries: HashMap<u128, Arc<RemoteAskEntry>>,
    pub(super) tombstones: HashSet<u128>,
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
        if state.tombstones.remove(&corr) {
            return RemoteAskRegistration::Cancelled;
        }
        if state.entries.len() >= crate::types::ASK_SLOTS || state.entries.contains_key(&corr) {
            return RemoteAskRegistration::Rejected;
        }
        let entry = Arc::new(RemoteAskEntry::new());
        state.entries.insert(corr, entry.clone());
        self.metrics.set_remote_ask_inflight(state.entries.len());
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
            self.insert_tombstone(&mut state, corr);
            false
        }
    }

    fn insert_tombstone(&self, state: &mut RemoteAskState, corr: u128) {
        if state.tombstones.contains(&corr) {
            return;
        }
        if state.tombstones.len() >= crate::types::ASK_SLOTS {
            let evicted = state
                .tombstones
                .iter()
                .next()
                .copied()
                .expect("full tombstone registry is non-empty");
            state.tombstones.remove(&evicted);
            self.metrics
                .ask_cancel_tombstone_evicted
                .fetch_add(1, Ordering::Relaxed);
        }
        state.tombstones.insert(corr);
    }

    fn remove(&self, corr: u128, entry: &Arc<RemoteAskEntry>) {
        let mut state = self.state.lock();
        if state
            .entries
            .get(&corr)
            .is_some_and(|current| Arc::ptr_eq(current, entry))
        {
            state.entries.remove(&corr);
            self.metrics.set_remote_ask_inflight(state.entries.len());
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
