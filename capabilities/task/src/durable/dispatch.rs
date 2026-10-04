use super::held::Held;
use super::{claim, cron, job, signals};
use crate::metrics::StorageOperation;
use crate::registry::Registry;
use crate::runtime::{InflightGuard, RuntimeShared};
use crate::storage::{
    StoredTask, TaskClaim, TaskLease, TaskStore, TaskStoreError, MAX_STORE_CLAIM_BATCH,
};
use crate::TaskFuture;
use futures_util::stream::{FuturesUnordered, StreamExt};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

enum Completed {
    Claimed {
        graph: bool,
        limit: usize,
        memory: Vec<crate::capacity::ByteLease>,
        result: Result<Vec<StoredTask>, TaskStoreError>,
        started: Instant,
        _inflight: InflightGuard,
    },
    Settled {
        id: crate::TaskId,
        graph: bool,
        lease: Option<TaskLease>,
        result: Result<job::Ran, TaskStoreError>,
    },
    Released(Vec<TaskLease>),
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
    releases: tokio_util::task::TaskTracker,
) -> Result<(), TaskStoreError> {
    let owner = *uuid::Uuid::new_v4().as_bytes();
    // 先于 `pending` 声明：被丢弃时 `pending` 先析构撤销在飞执行，`held` 再交还租约。
    let mut held = Held::new(shared.clone(), store.clone(), releases.clone());
    let mut pending: FuturesUnordered<TaskFuture<'static, Completed>> = FuturesUnordered::new();
    let mut active = [0; 2];
    let mut claiming = [false; 2];
    let mut next_claim = [Instant::now(); 2];
    let mut backoff_until = [Instant::now(); 2];
    let mut next_prune = Instant::now();
    let mut pruning = false;
    let mut cron_running = false;
    let mut next_cron = Instant::now();
    let skipped = Arc::new(cron::Skipped::default());
    let mut rejections = Rejections::default();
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
            let grace = shared.settings.result_ttl;
            pending.push(Box::pin(async move {
                Completed::Pruned(
                    tokio::time::timeout(timeout, store.prune(MAX_STORE_CLAIM_BATCH, grace))
                        .await
                        .unwrap_or(Err(TaskStoreError::Unavailable)),
                )
            }));
            pruning = true;
        }
        for lane in 0..2 {
            let available = capacity[lane]
                .saturating_sub(active[lane])
                .min(if lane == 0 {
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
                    let limit = available.min(MAX_STORE_CLAIM_BATCH);
                    let request = TaskClaim {
                        owner,
                        declarations,
                        limit,
                        lease_for: shared.settings.storage_lease_duration,
                    };
                    let store = store.clone();
                    let shared = shared.clone();
                    let releases = releases.clone();
                    pending.push(Box::pin(async move {
                        let started = Instant::now();
                        let result = claim::claim(&shared, &store, request, &releases).await;
                        Completed::Claimed {
                            graph,
                            limit,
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
                    Some(Completed::Claimed { graph, limit, mut memory, result, started, _inflight }) => {
                        let lane = usize::from(graph);
                        claiming[lane] = false;
                        match result {
                            // drain 前发出的领取照样交还：图 root 不经 external gate，否则会在 drain 中启动 mapper 或 reducer。
                            Ok(records) if stopping || !shared.external_open.load(Ordering::Acquire) => pending.push(release_claimed(&mut held, records)),
                            Ok(mut records) => {
                                // 第三方 store 多给的行没有执行槽与图内存额度，立即释放租约交还其他进程。
                                if records.len() > limit {
                                    let excess = records.split_off(limit);
                                    shared.metrics.record_storage_error(StorageOperation::Claim);
                                    tracing::error!(limit, returned = limit + excess.len(), "Task store claim returned more records than the requested limit; the excess leases are released");
                                    pending.push(release_claimed(&mut held, excess));
                                }
                                // 图配额和跨进程竞争允许部分领取，空闲执行槽仍需立即补满。
                                if !records.is_empty() {
                                    next_claim[lane] = Instant::now();
                                }
                                for record in records {
                                    let (id, lease) = (record.admission.id, record.lease);
                                    held.hold(lease);
                                    let task = job::run(shared.clone(), registry.clone(), store.clone(), signals.clone(), record, started, memory.pop());
                                    pending.push(Box::pin(async move { Completed::Settled { id, graph, lease, result: task.await } }));
                                    active[lane] += 1;
                                }
                            },
                            Err(error) => {
                                shared.metrics.record_storage_error(StorageOperation::Claim);
                                if !matches!(error, TaskStoreError::Unavailable | TaskStoreError::CommitUnknown(_)) {
                                    tracing::error!(%error, graph, "durable Task claim failed on a non-transient storage error; the dispatcher stops");
                                    drop(pending);
                                    held.release().await;
                                    return Err(error);
                                }
                                tracing::warn!(%error, graph, "durable Task claim failed; this lane retries after the storage backoff");
                                next_claim[lane] = next_claim[lane].min(Instant::now() + shared.settings.storage_retry_backoff());
                            },
                        }
                    },
                    Some(Completed::Settled { id, graph, lease, result }) => {
                        held.forget(lease);
                        active[usize::from(graph)] -= 1;
                        next_claim[usize::from(graph)] = Instant::now();
                        match result {
                            Ok(job::Ran::Settled) => signals.settled(id),
                            Ok(job::Ran::Released) => {},
                            // drain 或停机关闭了本机准入：记录已交还，属于正常摘流，不计拒绝也不退避。
                            Ok(job::Ran::Rejected(crate::TaskSubmitError::Closed | crate::TaskSubmitError::AdmissionTimeout))
                                if stopping || !shared.external_open.load(Ordering::Acquire) => {},
                            // 记录已交还而任务没有结束：不发完成提示，这条 lane 按存储退避，免得立即重领又在准入上等满时限。
                            Ok(job::Ran::Rejected(error)) => {
                                let lane = usize::from(graph);
                                backoff_until[lane] = Instant::now() + shared.settings.storage_retry_backoff();
                                next_claim[lane] = backoff_until[lane];
                                shared.metrics.record_reject(&error);
                                rejections.warn(id, error);
                            },
                            // 检查点在整段租期内只得到瞬时失败，记录已释放：立即重领只会再次失败，这条 lane 按存储退避。
                            Err(TaskStoreError::Unavailable) => {
                                let lane = usize::from(graph);
                                backoff_until[lane] = Instant::now() + shared.settings.storage_retry_backoff();
                                next_claim[lane] = backoff_until[lane];
                                tracing::warn!(task_id = %id, "durable Task checkpoint stayed unavailable for its lease; the record is released and this lane backs off");
                            },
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
                                let error = *error;
                                drop(pending);
                                held.release().await;
                                return Err(error);
                            }
                        }
                        pruning = false;
                        next_prune = match result {
                            Ok(pruned) if pruned == MAX_STORE_CLAIM_BATCH as u64 => Instant::now(),
                            Ok(_) => Instant::now() + shared.settings.result_ttl.min(std::time::Duration::from_secs(60)),
                            Err(_) => Instant::now() + shared.settings.storage_retry_backoff(),
                        };
                    },
                    Some(Completed::Cron(result)) => {
                        cron_running = false;
                        next_cron = Instant::now() + shared.settings.storage_poll_interval;
                        if let Err(error) = result {
                            shared.metrics.record_storage_error(StorageOperation::Cron);
                            next_cron = Instant::now() + if matches!(error, TaskStoreError::Unavailable | TaskStoreError::CronCommitUnknown(_)) {
                                shared.settings.storage_retry_backoff()
                            } else {
                                // 能读出 (id, incarnation) 的损坏行已由 store 按行上报；到这里的错误定位不到单条计划，本机 Cron 按租期退避后重扫。
                                tracing::error!(%error, "Cron scan failed on a non-transient storage error; Cron occurrences on this process pause for one storage lease");
                                shared.settings.storage_lease_duration
                            };
                        }
                    },
                    Some(Completed::Released(leases)) => {
                        for lease in leases {
                            held.forget(Some(lease));
                        }
                    },
                    None => {},
                }
            },
            // 接纳提示不早于 lane 的退避结束时刻，持续提交不能清掉准入拒绝与检查点失败设下的退避。
            () = signals.admitted[0].notified() => next_claim[0] = backoff_until[0].max(Instant::now()),
            () = signals.admitted[1].notified() => next_claim[1] = backoff_until[1].max(Instant::now()),
            () = tokio::time::sleep_until(wake) => {},
        }
    }
}

/// 准入拒绝在本机容量长期不足时每个退避间隔出现一次，warn 每 30 秒至多一条，其余计入下一条的 `suppressed`。
#[derive(Default)]
struct Rejections {
    next: Option<Instant>,
    suppressed: u64,
}

impl Rejections {
    fn warn(&mut self, id: crate::TaskId, error: crate::TaskSubmitError) {
        let now = Instant::now();
        if self.next.is_some_and(|next| now < next) {
            self.suppressed += 1;
            return;
        }
        let suppressed = std::mem::take(&mut self.suppressed);
        self.next = Some(now + std::time::Duration::from_secs(30));
        tracing::warn!(task_id = %id, %error, suppressed, "claimed durable Task was not admitted locally; the record is released and this lane backs off");
    }
}

fn release_claimed(held: &mut Held, records: Vec<StoredTask>) -> TaskFuture<'static, Completed> {
    let release = held.release_later(
        records
            .into_iter()
            .filter_map(|record| record.lease)
            .collect(),
    );
    Box::pin(async move { Completed::Released(release.await) })
}
