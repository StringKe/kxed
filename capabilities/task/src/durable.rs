use crate::metrics::StorageOperation;
use crate::registry::Registry;
use crate::runtime::{InflightGuard, RuntimeShared};
use crate::storage::{StoredTask, TaskClaim, TaskStore, TaskStoreError, MAX_STORE_CLAIM_BATCH};
use crate::TaskFuture;
use futures_util::stream::{FuturesUnordered, StreamExt};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use tokio::sync::Notify;
use tokio::task::JoinHandle;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

pub(crate) mod cron;
pub(crate) mod envelope;
mod job;
mod lease;
pub(crate) use lease::ExecutionLease;

pub(crate) struct DurableRuntime {
    pub store: Arc<dyn TaskStore>,
    pub changed: Arc<Notify>,
    stop: CancellationToken,
    handle: Mutex<Option<JoinHandle<Result<(), TaskStoreError>>>>,
}

impl DurableRuntime {
    pub fn start(
        store: Arc<dyn TaskStore>,
        shared: Arc<RuntimeShared>,
        registry: Arc<Registry>,
    ) -> Self {
        let stop = CancellationToken::new();
        let changed = Arc::new(Notify::new());
        let handle = tokio::spawn(dispatch(
            store.clone(),
            shared,
            registry,
            stop.clone(),
            changed.clone(),
        ));
        Self {
            store,
            changed,
            stop,
            handle: Mutex::new(Some(handle)),
        }
    }

    pub fn is_finished(&self) -> bool {
        self.handle
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .as_ref()
            .is_none_or(JoinHandle::is_finished)
    }

    pub async fn failure(&self) -> TaskStoreError {
        let handle = self
            .handle
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .take();
        match handle {
            Some(handle) => match handle.await {
                Ok(Err(error)) => error,
                _ => TaskStoreError::Unavailable,
            },
            None => TaskStoreError::Unavailable,
        }
    }

    pub async fn shutdown(&self, deadline: Instant) -> Result<(), crate::TaskControlError> {
        self.stop.cancel();
        let handle = self
            .handle
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .take();
        let Some(mut handle) = handle else {
            return Ok(());
        };
        match tokio::time::timeout_at(deadline, &mut handle).await {
            Ok(Ok(Ok(()))) => Ok(()),
            Ok(_) => Err(crate::TaskControlError::OwnerUnavailable),
            Err(_) => {
                handle.abort();
                let _ = handle.await;
                Err(crate::TaskControlError::Timeout)
            }
        }
    }
}

impl Drop for DurableRuntime {
    fn drop(&mut self) {
        self.stop.cancel();
        if let Some(handle) = self
            .handle
            .get_mut()
            .unwrap_or_else(|error| error.into_inner())
            .take()
        {
            handle.abort();
        }
    }
}

enum Completed {
    Claimed {
        result: Result<Vec<StoredTask>, TaskStoreError>,
        started: Instant,
        _inflight: InflightGuard,
    },
    Settled(Result<(), TaskStoreError>),
    Pruned(Result<u64, TaskStoreError>),
    Cron(Result<(), TaskStoreError>),
}

async fn dispatch(
    store: Arc<dyn TaskStore>,
    shared: Arc<RuntimeShared>,
    registry: Arc<Registry>,
    stop: CancellationToken,
    changed: Arc<Notify>,
) -> Result<(), TaskStoreError> {
    let owner = *uuid::Uuid::new_v4().as_bytes();
    let mut pending: FuturesUnordered<TaskFuture<'static, Completed>> = FuturesUnordered::new();
    let mut active = 0;
    let mut claiming = false;
    let mut next_claim = Instant::now();
    let mut next_prune = Instant::now();
    let mut pruning = false;
    let mut cron_running = false;
    let mut next_cron = Instant::now();
    let capacity = shared
        .settings
        .running_concurrency
        .min(shared.settings.ready_items)
        .min(shared.settings.result_items);
    loop {
        if stop.is_cancelled() || shared.stopping.load(Ordering::Acquire) {
            return Ok(());
        }
        if !cron_running && shared.settings.scheduling_enabled && Instant::now() >= next_cron {
            let admission = shared
                .admission
                .read()
                .unwrap_or_else(|error| error.into_inner());
            if shared.is_activated() && shared.external_open.load(Ordering::Acquire) {
                let inflight = InflightGuard::new(shared.inflight.clone(), shared.idle.clone());
                let store = store.clone();
                let shared = shared.clone();
                let registry = registry.clone();
                pending.push(Box::pin(async move {
                    let _inflight = inflight;
                    Completed::Cron(cron::tick(store, shared, registry).await)
                }));
                cron_running = true;
            }
            drop(admission);
            next_cron = Instant::now() + shared.settings.storage_poll_interval;
        }
        if !pruning
            && Instant::now() >= next_prune
            && shared.is_activated()
            && shared.external_open.load(Ordering::Acquire)
        {
            let store = store.clone();
            let timeout = shared.settings.control_deadline;
            pending.push(Box::pin(async move {
                Completed::Pruned(
                    tokio::time::timeout(timeout, store.prune(MAX_STORE_CLAIM_BATCH))
                        .await
                        .unwrap_or(Err(TaskStoreError::Unavailable)),
                )
            }));
            pruning = true;
        }
        if !claiming && active < capacity && Instant::now() >= next_claim {
            let declarations = registry.stored_declarations();
            let admission = shared
                .admission
                .read()
                .unwrap_or_else(|error| error.into_inner());
            if shared.is_activated()
                && shared.external_open.load(Ordering::Acquire)
                && !declarations.is_empty()
            {
                let inflight = InflightGuard::new(shared.inflight.clone(), shared.idle.clone());
                let request = TaskClaim {
                    owner,
                    declarations,
                    limit: (capacity - active).min(MAX_STORE_CLAIM_BATCH),
                    lease_for: shared.settings.storage_lease_duration,
                };
                let store = store.clone();
                let timeout = shared.settings.control_deadline;
                pending.push(Box::pin(async move {
                    let started = Instant::now();
                    let result = tokio::time::timeout(timeout, store.claim(request))
                        .await
                        .unwrap_or(Err(TaskStoreError::Unavailable));
                    Completed::Claimed {
                        result,
                        started,
                        _inflight: inflight,
                    }
                }));
                claiming = true;
            }
            drop(admission);
            next_claim = Instant::now() + shared.settings.storage_poll_interval;
        }
        tokio::select! {
            biased;
            () = stop.cancelled() => return Ok(()),
            completed = pending.next(), if !pending.is_empty() => {
                match completed {
                    Some(Completed::Claimed { result, started, _inflight }) => {
                        claiming = false;
                        match result {
                            Ok(records) => for record in records {
                                let task = job::run(shared.clone(), registry.clone(), store.clone(), record, started);
                                pending.push(Box::pin(async move { Completed::Settled(task.await) }));
                                active += 1;
                            },
                            Err(error) => {
                                shared.metrics.record_storage_error(StorageOperation::Claim);
                                if !matches!(error, TaskStoreError::Unavailable | TaskStoreError::CommitUnknown(_)) {
                                    return Err(error);
                                }
                            },
                        }
                    },
                    Some(Completed::Settled(result)) => {
                        active -= 1;
                        result?;
                        changed.notify_waiters();
                    },
                    Some(Completed::Pruned(result)) => {
                        if result.is_err() {
                            shared.metrics.record_storage_error(StorageOperation::Prune);
                        }
                        pruning = false;
                        next_prune = if result == Ok(MAX_STORE_CLAIM_BATCH as u64) {
                            Instant::now()
                        } else {
                            Instant::now() + shared.settings.result_ttl.min(std::time::Duration::from_secs(60))
                        };
                    },
                    Some(Completed::Cron(result)) => {
                        cron_running = false;
                        next_cron = Instant::now() + shared.settings.storage_poll_interval;
                        if let Err(error) = result {
                            shared.metrics.record_storage_error(StorageOperation::Cron);
                            if !matches!(error, TaskStoreError::Unavailable | TaskStoreError::CronCommitUnknown(_)) {
                                return Err(error);
                            }
                        }
                        changed.notify_waiters();
                    },
                    None => {},
                }
            },
            () = changed.notified() => {},
            () = tokio::time::sleep(shared.settings.storage_poll_interval) => {},
        }
    }
}
