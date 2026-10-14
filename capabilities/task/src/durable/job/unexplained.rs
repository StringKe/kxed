use super::Ran;
use crate::codec::encode_bounded;
use crate::durable::envelope::{ENVELOPE_FORMAT, MAX_UNEXPLAINED_CLAIMS};
use crate::durable::failure::record_error;
use crate::durable::finish::persisted;
use crate::entry::{StoredOutcome, StoredResult};
use crate::metrics::StorageOperation;
use crate::runtime::RuntimeShared;
use crate::storage::{StoredTaskType, TaskLease, TaskStore, TaskStoreError};
use crate::{TaskStatus, MIN_ENCODED_RESULT_BYTES};

/// 另一信封格式的记录由另一版本的 binary 执行：不计次、不结算，租约留到期后交给其他进程重领。
/// 信封格式不同的版本混跑时，每个租期都会在这里记一次，提示运维整批替换。
pub(super) fn foreign(
    shared: &RuntimeShared,
    token: TaskLease,
    task_type: &StoredTaskType,
    format: u8,
) {
    shared.metrics.record_foreign_format();
    tracing::error!(
        task_id = %token.id,
        identity = %task_type.name,
        record_format = format,
        binary_format = ENVELOPE_FORMAT,
        "durable Task record uses another envelope format and is held until its lease expires for a binary that reads it; binaries with different envelope formats must not run together, replace all processes in one batch"
    );
}

/// 信封格式相同却无法按本版本解释的记录：前几次保留租约到期，交给声明可能更新的进程；
/// 次数到上限后结算为失败，让它进入保留期回收，而不是每个租期都被重领一次。
pub(super) async fn record(
    shared: &RuntimeShared,
    store: &dyn TaskStore,
    token: TaskLease,
    task_type: &StoredTaskType,
    dead_letter: bool,
) -> Result<Ran, TaskStoreError> {
    let deadline = shared.settings.control_deadline();
    let held = tokio::time::timeout(deadline, store.hold_unexplained(token)).await;
    // 计数没写进去（租约已失效或存储暂时不可用）时按原样保留到租约到期，下次领取再计。
    let Ok(Ok(Some(count))) = held else {
        return Err(TaskStoreError::CorruptRecord);
    };
    if count < MAX_UNEXPLAINED_CLAIMS {
        shared.metrics.record_unexplained(false);
        return Err(TaskStoreError::CorruptRecord);
    }
    let unreadable = StoredResult {
        kind: task_type.kind,
        version: task_type.version,
        outcome: StoredOutcome::FailedUnreadable,
    };
    let wire = encode_bounded(&unreadable, MIN_ENCODED_RESULT_BYTES)
        .map_err(|_| TaskStoreError::CorruptRecord)?;
    let (status, retention) = persisted(TaskStatus::Failed, dead_letter, &shared.settings);
    let finish = store.finish(token, status, wire, retention);
    let result = tokio::time::timeout(deadline, finish).await;
    match result {
        Ok(Ok(true)) => {
            shared.metrics.record_unexplained(true);
            tracing::error!(
                task_id = %token.id,
                identity = %task_type.name,
                version = task_type.version,
                claims = count,
                "durable Task record cannot be interpreted by this version and is settled as failed"
            );
            Ok(Ran::Settled)
        }
        Ok(Ok(false)) => Ok(Ran::Released),
        _ => {
            shared
                .metrics
                .record_storage_error(StorageOperation::Finish);
            record_error(&result).map_or(Ok(Ran::Released), Err)
        }
    }
}
