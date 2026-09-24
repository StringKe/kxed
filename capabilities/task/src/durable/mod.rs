use crate::metrics::StorageOperation;
use crate::registry::Registry;
use crate::runtime::{InflightGuard, RuntimeShared};
use crate::storage::{StoredTask, TaskClaim, TaskStore, TaskStoreError, MAX_STORE_CLAIM_BATCH};
use crate::TaskFuture;
use futures_util::stream::{FuturesUnordered, StreamExt};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use tokio::task::JoinHandle;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

pub(crate) mod cron;
pub(crate) mod envelope;
pub(crate) mod graph;
mod job;
mod lease;
pub(crate) mod linked;
pub(crate) mod remote;
mod signals;
pub(crate) use lease::ExecutionLease;

pub(crate) struct DurableRuntime {
    pub store: Arc<dyn TaskStore>,
    pub signals: Arc<signals::Signals>,
    pub linked: linked::LinkedCancellation,
    stop: CancellationToken,
    handle: Mutex<Option<JoinHandle<Result<(), TaskStoreError>>>>,
}

impl DurableRuntime {
    pub fn start(
        store: Arc<dyn TaskStore>,
        shared: Arc<RuntimeShared>,
        registry: Arc<Registry>,
        control: Arc<dyn crate::TaskControlAdapter>,
    ) -> Self {
        let stop = CancellationToken::new();
        let (signals, notifications) = signals::Signals::new();
        let signals = Arc::new(signals);
        let (linked, requests) = linked::LinkedCancellation::new(&shared.settings, stop.clone());
        let dispatcher = dispatch(
            store.clone(),
            shared.clone(),
            registry,
            stop.clone(),
            signals.clone(),
        );
        let cancellations = linked::run(
            requests,
            store.clone(),
            shared,
            signals.clone(),
            stop.clone(),
        );
        let forwarding = signals::forward(notifications, control, stop.clone());
        let handle = tokio::spawn(async move {
            tokio::try_join!(dispatcher, cancellations, forwarding).map(|_| ())
        });
        Self {
            store,
            signals,
            linked,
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
        graph: bool,
        memory: Vec<crate::capacity::ByteLease>,
        result: Result<Vec<StoredTask>, TaskStoreError>,
        started: Instant,
        _inflight: InflightGuard,
    },
    Settled {
        id: crate::TaskId,
        graph: bool,
        result: Result<(), TaskStoreError>,
    },
    Pruned(Result<u64, TaskStoreError>),
    Cron(Result<(), TaskStoreError>),
}

async fn dispatch(
    store: Arc<dyn TaskStore>,
    shared: Arc<RuntimeShared>,
    registry: Arc<Registry>,
    stop: CancellationToken,
    signals: Arc<signals::Signals>,
) -> Result<(), TaskStoreError> {
    let owner = *uuid::Uuid::new_v4().as_bytes();
    let mut pending: FuturesUnordered<TaskFuture<'static, Completed>> = FuturesUnordered::new();
    let mut active = [0; 2];
    let mut claiming = [false; 2];
    let mut next_claim = [Instant::now(); 2];
    let mut next_prune = Instant::now();
    let mut pruning = false;
    let mut cron_running = false;
    let mut next_cron = Instant::now();
    let normal_capacity = if shared.adapter.local_execution_allowed() {
        shared
            .settings
            .running_concurrency
            .min(shared.settings.ready_items)
            .min(shared.settings.result_items)
    } else {
        0
    };
    let capacity = [normal_capacity, shared.settings.result_items];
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
                let signals = signals.clone();
                pending.push(Box::pin(async move {
                    let _inflight = inflight;
                    Completed::Cron(cron::tick(store, shared, registry, signals).await)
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
        for lane in 0..2 {
            let available = (capacity[lane] - active[lane]).min(if lane == 0 {
                shared.available_execution()
            } else if shared.settings.scheduling_enabled {
                MAX_STORE_CLAIM_BATCH
            } else {
                0
            });
            if !claiming[lane] && available > 0 && Instant::now() >= next_claim[lane] {
                let graph = lane == 1;
                let (declarations, reserved_bytes) = if graph {
                    registry.stored_graph_claim(&shared.settings)
                } else {
                    (registry.stored_declarations(Some(false)), 0)
                };
                let memory: Vec<_> = if graph && !declarations.is_empty() {
                    (0..available.min(MAX_STORE_CLAIM_BATCH))
                        .map_while(|_| shared.graph_bytes_pool.try_acquire(reserved_bytes))
                        .collect()
                } else {
                    Vec::new()
                };
                let available = if graph { memory.len() } else { available };
                let admission = shared
                    .admission
                    .read()
                    .unwrap_or_else(|error| error.into_inner());
                if shared.is_activated()
                    && shared.external_open.load(Ordering::Acquire)
                    && !declarations.is_empty()
                    && available > 0
                {
                    let inflight = InflightGuard::new(shared.inflight.clone(), shared.idle.clone());
                    let request = TaskClaim {
                        owner,
                        declarations,
                        limit: available.min(MAX_STORE_CLAIM_BATCH),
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
                            graph,
                            memory,
                            result,
                            started,
                            _inflight: inflight,
                        }
                    }));
                    claiming[lane] = true;
                }
                drop(admission);
                next_claim[lane] = Instant::now() + shared.settings.storage_poll_interval;
            }
        }
        tokio::select! {
            biased;
            () = stop.cancelled() => return Ok(()),
            completed = pending.next(), if !pending.is_empty() => {
                match completed {
                    Some(Completed::Claimed { graph, mut memory, result, started, _inflight }) => {
                        let lane = usize::from(graph);
                        claiming[lane] = false;
                        match result {
                            Ok(records) => {
                                // 图配额和跨进程竞争允许部分领取，空闲执行槽仍需立即补满。
                                if !records.is_empty() {
                                    next_claim[lane] = Instant::now();
                                }
                                for record in records {
                                    let id = record.admission.id;
                                    let task = job::run(shared.clone(), registry.clone(), store.clone(), signals.clone(), record, started, memory.pop());
                                    pending.push(Box::pin(async move { Completed::Settled { id, graph, result: task.await } }));
                                    active[lane] += 1;
                                }
                            },
                            Err(error) => {
                                shared.metrics.record_storage_error(StorageOperation::Claim);
                                if !matches!(error, TaskStoreError::Unavailable | TaskStoreError::CommitUnknown(_)) {
                                    return Err(error);
                                }
                            },
                        }
                    },
                    Some(Completed::Settled { id, graph, result }) => {
                        active[usize::from(graph)] -= 1;
                        result?;
                        next_claim[usize::from(graph)] = Instant::now();
                        signals.settled(id);
                    },
                    Some(Completed::Pruned(result)) => {
                        if result.is_err() {
                            shared.metrics.record_storage_error(StorageOperation::Prune);
                        }
                        if let Err(error) = &result {
                            if !matches!(error, TaskStoreError::Unavailable | TaskStoreError::CommitUnknown(_)) {
                                return Err(*error);
                            }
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
                        next_claim = [Instant::now(); 2];
                    },
                    None => {},
                }
            },
            () = signals.admitted.notified() => {
                next_claim = [Instant::now(); 2];
            },
            () = tokio::time::sleep(shared.settings.storage_poll_interval) => {},
        }
    }
}
