use crate::metrics::{StorageOperation, TaskMetrics};
use crate::runtime::RuntimeShared;
use crate::storage::{TaskLease, TaskStore, TaskStoreError};
use tokio::time::error::Elapsed;

/// 存储对已领取记录返回的非暂时错误：只停止这一条记录，`record` 计数加一并带 task_id 记日志。
pub(super) fn record_error<T>(
    result: &Result<Result<T, TaskStoreError>, Elapsed>,
) -> Option<TaskStoreError> {
    match result {
        Ok(Err(error))
            if !matches!(
                error,
                TaskStoreError::Unavailable | TaskStoreError::CommitUnknown(_)
            ) =>
        {
            Some(*error)
        }
        _ => None,
    }
}

pub(super) async fn release(shared: &RuntimeShared, store: &dyn TaskStore, token: TaskLease) {
    let result = tokio::time::timeout(shared.settings.control_deadline, store.release(token)).await;
    if matches!(result, Ok(Ok(_))) {
        return;
    }
    shared
        .metrics
        .record_storage_error(StorageOperation::Release);
    if let Some(error) = record_error(&result) {
        shared
            .metrics
            .record_storage_error(StorageOperation::Record);
        tracing::error!(task_id = %token.id, %error, "durable Task lease release failed; the record is retried after its lease expires");
    }
}

/// 停机写回失败的下一个 owner 会多计一次接管；非暂时错误要能按 task_id 追到这一次。
pub(super) fn interrupt_failed<T>(
    metrics: &TaskMetrics,
    token: TaskLease,
    result: &Result<Result<T, TaskStoreError>, Elapsed>,
) {
    metrics.record_storage_error(StorageOperation::Checkpoint);
    if let Some(error) = record_error(result) {
        metrics.record_storage_error(StorageOperation::Record);
        tracing::error!(task_id = %token.id, %error, "durable Task interrupt write-back failed; the next owner counts this attempt as a takeover");
    }
}
