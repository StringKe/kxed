use super::{claim, cron, job, signals};
use crate::metrics::StorageOperation;
use crate::registry::Registry;
use crate::runtime::{InflightGuard, RuntimeShared};
use crate::storage::{StoredTask, TaskClaim, TaskStore, TaskStoreError, MAX_STORE_CLAIM_BATCH};
use crate::TaskFuture;
use futures_util::stream::{FuturesUnordered, StreamExt};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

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
    Released,
    Pruned(Result<u64, TaskStoreError>),
    Cron(Result<(), TaskStoreError>),
}

/// 停止后仍驱动在飞的执行直到它们各自 release，直接丢弃会让租约空占一个租期才被接管。
pub(super) async fn run(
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
    let skipped = Arc::new(cron::Skipped::default());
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
        let stopping = stop.is_cancelled() || shared.stopping.load(Ordering::Acquire);
        if stopping && pending.is_empty() {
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
                let skipped = skipped.clone();
                pending.push(Box::pin(async move {
                    let _inflight = inflight;
                    Completed::Cron(cron::tick(store, shared, registry, signals, skipped).await)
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
                    let shared = shared.clone();
                    pending.push(Box::pin(async move {
                        let started = Instant::now();
                        let result = claim::claim(&shared, &store, request).await;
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
        let now = Instant::now();
        // 只看未来的领取与 cron 时刻：已到期但没有空槽的 lane 不能让循环空转。
        let wake = next_claim
            .iter()
            .copied()
            .chain((!cron_running).then_some(next_cron))
            .filter(|at| *at > now)
            .fold(now + shared.settings.storage_poll_interval, Instant::min);
        tokio::select! {
            biased;
            () = stop.cancelled(), if !stopping => {},
            completed = pending.next(), if !pending.is_empty() => {
                match completed {
                    Some(Completed::Claimed { graph, mut memory, result, started, _inflight }) => {
                        let lane = usize::from(graph);
                        claiming[lane] = false;
                        match result {
                            Ok(records) if stopping => pending.push(release_claimed(shared.clone(), store.clone(), records)),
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
                                next_claim[lane] = next_claim[lane].min(Instant::now() + shared.settings.storage_retry_backoff());
                            },
                        }
                    },
                    Some(Completed::Settled { id, graph, result }) => {
                        active[usize::from(graph)] -= 1;
                        next_claim[usize::from(graph)] = Instant::now();
                        match result {
                            Ok(()) => signals.settled(id),
                            // 非暂时错误只属于这条记录：租约留到期满作为退避，其他进程之后再试，本机继续领取。
                            Err(error) => {
                                shared.metrics.record_storage_error(StorageOperation::Record);
                                tracing::error!(task_id = %id, %error, "durable Task execution stopped; its lease is held until expiry");
                            },
                        }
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
                            next_cron = Instant::now() + shared.settings.storage_retry_backoff();
                        }
                    },
                    Some(Completed::Released) | None => {},
                }
            },
            () = signals.admitted[0].notified() => next_claim[0] = Instant::now(),
            () = signals.admitted[1].notified() => next_claim[1] = Instant::now(),
            () = tokio::time::sleep_until(wake) => {},
        }
    }
}

fn release_claimed(
    shared: Arc<RuntimeShared>,
    store: Arc<dyn TaskStore>,
    records: Vec<StoredTask>,
) -> TaskFuture<'static, Completed> {
    Box::pin(async move {
        for token in records.into_iter().filter_map(|record| record.lease) {
            job::release(&shared, &*store, token).await;
        }
        Completed::Released
    })
}
