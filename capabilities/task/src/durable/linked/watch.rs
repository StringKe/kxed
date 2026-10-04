use super::Request;
use crate::durable::signals::Signals;
use crate::entry::{StoredOutcome, StoredResult};
use crate::metrics::StorageOperation;
use crate::runtime::RuntimeShared;
use crate::storage::{Inspection, StoredTaskType, TaskStore, TaskStoreError};
use crate::{CancellationToken, TaskId, TaskStatus, TaskSubmitError};
use kxed_core::audit::Actor;
use std::sync::Arc;
use tokio_util::sync::CancellationToken as StopToken;

struct Watched {
    id: TaskId,
    task_type: StoredTaskType,
    actor: Actor,
}

pub(super) async fn admit(
    request: Request,
    store: Arc<dyn TaskStore>,
    shared: Arc<RuntimeShared>,
    signals: Arc<Signals>,
    stop: StopToken,
) {
    let Request {
        admission,
        mode,
        cancellation,
        deadline,
        reservation,
        inflight,
        reply,
    } = request;
    let id = admission.id;
    let due = admission.due_unix_millis;
    let watched = Watched {
        id,
        task_type: admission.task_type.clone(),
        actor: admission.actor.clone(),
    };
    let outcome = if cancellation.is_cancelled() {
        Err(TaskSubmitError::CancelledBeforeAdmission)
    } else if tokio::time::Instant::now() >= deadline {
        Err(TaskSubmitError::AdmissionTimeout)
    } else {
        store
            .admit_within(admission, deadline)
            .await
            .map_err(|error| match error {
                TaskStoreError::IdempotencyConflict => TaskSubmitError::IdempotencyConflict,
                other => TaskSubmitError::Storage(other),
            })
    };
    drop(reservation.bytes);
    drop(inflight);
    let fresh = outcome == Ok(id);
    let uncertain = matches!(
        outcome,
        Err(TaskSubmitError::Storage(TaskStoreError::CommitUnknown(unknown))) if unknown == id
    );
    if outcome.is_ok() {
        signals.admitted_due(mode, due);
    }
    let _ = reply.send(outcome);
    if fresh || uncertain {
        // 非暂时错误只属于这条记录：结束它的监听并释放槽位，持久 runtime 继续运行。
        let watching = watch(
            watched,
            fresh,
            cancellation,
            store,
            shared.clone(),
            signals,
            stop,
        );
        if let Err(error) = watching.await {
            shared
                .metrics
                .record_storage_error(StorageOperation::Record);
            tracing::error!(task_id = %id, %error, "linked Task cancellation watch stopped");
        }
    }
    drop(reservation._slot);
}

async fn watch(
    watched: Watched,
    mut confirmed: bool,
    token: CancellationToken,
    store: Arc<dyn TaskStore>,
    shared: Arc<RuntimeShared>,
    signals: Arc<Signals>,
    stop: StopToken,
) -> Result<(), TaskStoreError> {
    let Watched {
        id,
        task_type,
        actor,
    } = watched;
    let result = StoredResult {
        kind: task_type.kind,
        version: task_type.version,
        outcome: StoredOutcome::Cancelled,
    };
    let wire = crate::codec::encode_bounded(&result, crate::MIN_ENCODED_RESULT_BYTES)
        .map_err(|_| TaskStoreError::InvalidRecord)?;
    // 确认未知的写入若一个租期内仍不可见，就当作从未提交：继续等只会永久占住结果槽位。
    let unconfirmed_until = tokio::time::Instant::now() + shared.settings.storage_lease_duration;
    let mut hinted = signals.subscribe(id);
    loop {
        if stop.is_cancelled() && !token.is_cancelled() {
            return Ok(());
        }
        let timeout = shared.settings.control_deadline;
        let mut failed = false;
        if token.is_cancelled() && confirmed {
            let result = tokio::time::timeout(
                timeout,
                store.cancel(id, wire.clone(), shared.settings.result_ttl, actor.clone()),
            )
            .await
            .unwrap_or(Err(TaskStoreError::CommitUnknown(id)));
            match result {
                Ok(status) => {
                    if let Some(status) = status {
                        shared
                            .metrics
                            .record_cancel(status != TaskStatus::Cancelled);
                    }
                    if status == Some(TaskStatus::Cancelled) {
                        if let Some(entry) = shared.lookup(id) {
                            shared.cancel(&entry);
                        }
                    }
                    signals.settled(id);
                    return Ok(());
                }
                Err(error) => {
                    retry(&shared, StorageOperation::Cancel, error)?;
                    failed = true;
                }
            }
        } else {
            // 未触发的监听随停机返回，不能让在途查询占掉停机预算。
            let inspect = tokio::time::timeout(timeout, store.inspect(id));
            let result = tokio::select! {
                biased;
                () = stop.cancelled(), if !token.is_cancelled() => return Ok(()),
                result = inspect => result.unwrap_or(Err(TaskStoreError::Unavailable)),
            };
            match result {
                Ok(Inspection::Found(snapshot)) => {
                    if snapshot.task_type != task_type {
                        return Err(TaskStoreError::CorruptRecord);
                    }
                    if snapshot.status.is_terminal() {
                        return Ok(());
                    }
                    confirmed = true;
                    if token.is_cancelled() {
                        continue;
                    }
                }
                Ok(Inspection::Expired { .. }) => return Ok(()),
                Ok(Inspection::Absent)
                    if confirmed || tokio::time::Instant::now() >= unconfirmed_until =>
                {
                    return Ok(())
                }
                Ok(Inspection::Absent) => {}
                Err(error) => {
                    retry(&shared, StorageOperation::Inspect, error)?;
                    failed = true;
                }
            }
        }
        // 已确认的记录靠完成提示发现终态，提示丢失时按租期兜底；确认未知的记录要在一个租期内判定，保留短轮询。
        let idle = if failed {
            shared.settings.storage_retry_backoff()
        } else if confirmed {
            shared.settings.storage_lease_duration
        } else {
            shared.settings.storage_poll_interval
        };
        tokio::select! {
            () = token.cancelled(), if !token.is_cancelled() => {},
            () = stop.cancelled(), if !stop.is_cancelled() => {},
            () = hinted.changed() => {},
            () = tokio::time::sleep(idle) => {},
        }
    }
}

fn retry(
    shared: &RuntimeShared,
    operation: StorageOperation,
    error: TaskStoreError,
) -> Result<(), TaskStoreError> {
    shared.metrics.record_storage_error(operation);
    match error {
        TaskStoreError::Unavailable | TaskStoreError::CommitUnknown(_) => Ok(()),
        other => Err(other),
    }
}
