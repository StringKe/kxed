use crate::task::capacity::{CapacityLease, CapacityPool};
use crate::task::entry::Entry;
use crate::task::{CancellationToken, IdempotencyKey, TaskSubmitError};
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::{Arc, Mutex};
use tokio::sync::{Notify, watch};
use tokio::time::Instant;

mod chain;
#[cfg(all(test, feature = "task-sqlite"))]
mod chain_tests;
mod fingerprint;
#[cfg(test)]
mod fingerprint_tests;
mod reservation;

pub(crate) use fingerprint::Fingerprint;

#[derive(Clone, Eq)]
struct Scope {
    name: &'static str,
    key: IdempotencyKey,
}

impl Scope {
    fn new(name: &'static str, key: IdempotencyKey) -> Self {
        Self { name, key }
    }

    fn bytes(&self) -> usize {
        self.key.as_str().len()
    }
}

impl PartialEq for Scope {
    fn eq(&self, other: &Self) -> bool {
        self.name == other.name && self.key == other.key
    }
}

impl Hash for Scope {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.name.hash(state);
        self.key.hash(state);
    }
}

struct Record {
    fingerprint: Fingerprint,
    nonce: u64,
    entry: Option<Arc<Entry>>,
    published: bool,
    terminal: Option<TerminalRetention>,
    signal: watch::Sender<bool>,
    _lease: CapacityLease,
}

#[derive(Clone, Copy)]
struct TerminalRetention {
    generation: u64,
    expires: Instant,
}

#[derive(Default)]
struct LedgerState {
    next_nonce: u64,
    scopes: HashMap<Scope, Record>,
    tasks: HashMap<crate::task::TaskId, Scope>,
}

pub(crate) struct IdempotencyLedger {
    pool: CapacityPool,
    state: Mutex<LedgerState>,
    changed: Notify,
}

pub(crate) enum Admission {
    Existing(Arc<Entry>),
    Fresh(Reservation),
}

pub(crate) struct Reservation {
    ledger: Arc<IdempotencyLedger>,
    scope: Scope,
    nonce: u64,
    active: bool,
}

enum Inspection {
    Existing(Arc<Entry>),
    Pending(watch::Receiver<bool>),
    Conflict,
    Missing,
}

impl IdempotencyLedger {
    pub fn new(items: usize, key_bytes: usize) -> Arc<Self> {
        Arc::new(Self {
            pool: CapacityPool::new(items, key_bytes),
            state: Mutex::new(LedgerState::default()),
            changed: Notify::new(),
        })
    }

    pub async fn admit(
        self: &Arc<Self>,
        name: &'static str,
        key: IdempotencyKey,
        fingerprint: Fingerprint,
        deadline: Instant,
        cancellation: Option<CancellationToken>,
    ) -> Result<Admission, TaskSubmitError> {
        let scope = Scope::new(name, key);
        if !self.pool.accepts(scope.bytes()) {
            return Err(TaskSubmitError::TooLarge);
        }
        loop {
            if cancellation
                .as_ref()
                .is_some_and(CancellationToken::is_cancelled)
            {
                return Err(TaskSubmitError::CancelledBeforeAdmission);
            }
            if Instant::now() >= deadline {
                return Err(TaskSubmitError::AdmissionTimeout);
            }
            let changed = self.changed.notified();
            match self.inspect(&scope, &fingerprint) {
                Inspection::Existing(entry) => return Ok(Admission::Existing(entry)),
                Inspection::Conflict => return Err(TaskSubmitError::IdempotencyConflict),
                Inspection::Pending(mut ready) => {
                    tokio::select! {
                        _ = ready.changed() => {},
                        _ = wait_cancelled(cancellation.clone()) => {
                            return Err(TaskSubmitError::CancelledBeforeAdmission);
                        }
                        _ = tokio::time::sleep_until(deadline) => {
                            return Err(TaskSubmitError::AdmissionTimeout);
                        }
                    }
                }
                Inspection::Missing => {
                    let acquired = tokio::select! {
                        result = self.pool.acquire_raw(scope.bytes()) => result?,
                        _ = changed => continue,
                        _ = wait_cancelled(cancellation.clone()) => {
                            return Err(TaskSubmitError::CancelledBeforeAdmission);
                        }
                        _ = tokio::time::sleep_until(deadline) => {
                            return Err(TaskSubmitError::AdmissionTimeout);
                        }
                    };
                    if let Some(admission) =
                        self.try_insert(scope.clone(), fingerprint.clone(), acquired)
                    {
                        return Ok(admission);
                    }
                }
            }
        }
    }

    fn inspect(&self, scope: &Scope, fingerprint: &Fingerprint) -> Inspection {
        let mut state = self.lock();
        let expired = state
            .scopes
            .get(scope)
            .and_then(|record| record.terminal)
            .is_some_and(|retention| retention.expires <= Instant::now());
        if expired {
            if let Some(record) = state.scopes.remove(scope) {
                if let Some(entry) = record.entry {
                    state.tasks.remove(&entry.id);
                }
                record.signal.send_replace(true);
            }
            self.changed.notify_waiters();
        }
        let Some(record) = state.scopes.get(scope) else {
            return Inspection::Missing;
        };
        if record.fingerprint != *fingerprint {
            return Inspection::Conflict;
        }
        match (&record.entry, record.published) {
            (Some(entry), true) => Inspection::Existing(entry.clone()),
            _ => Inspection::Pending(record.signal.subscribe()),
        }
    }

    fn try_insert(
        self: &Arc<Self>,
        scope: Scope,
        fingerprint: Fingerprint,
        lease: CapacityLease,
    ) -> Option<Admission> {
        let mut state = self.lock();
        if state.scopes.contains_key(&scope) {
            return None;
        }
        state.next_nonce = state.next_nonce.wrapping_add(1);
        let nonce = state.next_nonce;
        let (signal, _) = watch::channel(false);
        state.scopes.insert(
            scope.clone(),
            Record {
                fingerprint,
                nonce,
                entry: None,
                published: false,
                terminal: None,
                signal,
                _lease: lease,
            },
        );
        drop(state);
        self.changed.notify_waiters();
        Some(Admission::Fresh(Reservation {
            ledger: self.clone(),
            scope,
            nonce,
            active: true,
        }))
    }

    fn prepare_publish(&self, scope: &Scope, nonce: u64, entry: Arc<Entry>) -> bool {
        let mut state = self.lock();
        let Some(record) = state.scopes.get_mut(scope) else {
            return false;
        };
        if record.nonce != nonce || record.entry.is_some() {
            return false;
        }
        record.entry = Some(entry.clone());
        state.tasks.insert(entry.id, scope.clone());
        true
    }

    fn finish_publish(&self, scope: &Scope, nonce: u64) -> bool {
        let mut state = self.lock();
        let Some(record) = state.scopes.get_mut(scope) else {
            return false;
        };
        if record.nonce != nonce || record.published || record.entry.is_none() {
            return false;
        }
        record.published = true;
        let signal = record.signal.clone();
        drop(state);
        signal.send_replace(true);
        self.changed.notify_waiters();
        true
    }

    fn abort_publish(&self, scope: &Scope, nonce: u64, id: crate::task::TaskId) {
        let mut state = self.lock();
        let matches = state.scopes.get(scope).is_some_and(|record| {
            record.nonce == nonce && !record.published && record.entry.is_some()
        });
        if !matches {
            return;
        }
        state.tasks.remove(&id);
        if let Some(record) = state.scopes.remove(scope) {
            drop(state);
            record.signal.send_replace(true);
            self.changed.notify_waiters();
        }
    }

    fn rollback(&self, scope: &Scope, nonce: u64) {
        let mut state = self.lock();
        let matches = state
            .scopes
            .get(scope)
            .is_some_and(|record| record.nonce == nonce && record.entry.is_none());
        if let Some(record) = matches.then(|| state.scopes.remove(scope)).flatten() {
            drop(state);
            record.signal.send_replace(true);
            self.changed.notify_waiters();
        }
    }

    pub fn mark_terminal(&self, id: crate::task::TaskId, generation: u64, expires: Instant) {
        let mut state = self.lock();
        let Some(scope) = state.tasks.get(&id).cloned() else {
            return;
        };
        if let Some(record) = state.scopes.get_mut(&scope) {
            record.terminal = Some(TerminalRetention {
                generation,
                expires,
            });
        }
    }

    pub fn remove_terminal(&self, id: crate::task::TaskId, generation: u64) {
        let mut state = self.lock();
        let Some(scope) = state.tasks.get(&id).cloned() else {
            return;
        };
        let matches = state
            .scopes
            .get(&scope)
            .and_then(|record| record.terminal)
            .is_some_and(|retention| retention.generation == generation);
        if !matches {
            return;
        }
        state.tasks.remove(&id);
        if let Some(record) = state.scopes.remove(&scope) {
            drop(state);
            record.signal.send_replace(true);
            self.changed.notify_waiters();
        }
    }

    pub fn clear(&self) {
        let mut state = self.lock();
        let records = state
            .scopes
            .drain()
            .map(|(_, record)| record)
            .collect::<Vec<_>>();
        state.tasks.clear();
        drop(state);
        for record in records {
            record.signal.send_replace(true);
        }
        self.changed.notify_waiters();
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, LedgerState> {
        self.state.lock().unwrap_or_else(|error| error.into_inner())
    }
}

async fn wait_cancelled(cancellation: Option<CancellationToken>) {
    reservation::wait_cancelled(cancellation).await;
}
