use super::Ran;
use crate::task::codec::encode_bounded;
use crate::task::durable::envelope::{ENVELOPE_FORMAT, MAX_UNEXPLAINED_CLAIMS};
use crate::task::durable::failure::record_error;
use crate::task::durable::finish::persisted;
use crate::task::entry::{StoredOutcome, StoredResult};
use crate::task::metrics::StorageOperation;
use crate::task::runtime::RuntimeShared;
use crate::task::storage::{StoredTaskType, TaskLease, TaskStore, TaskStoreError};
use crate::task::{TaskStatus, MIN_ENCODED_RESULT_BYTES};

/// 信封格式号不在本地可读集合内时，不计次、不结算，保留租约至自然到期供支持该格式的节点重领，并输出错误日志提示统一部署版本。
pub(super) fn foreign(
    shared: &RuntimeShared,
    token: TaskLease,
    task_type: &StoredTaskType,
    format: u8,
) {
    shared.metrics.record_foreign_format();
    tracing::error!(
        task_id = %token.id,
        name = %task_type.name,
        record_format = format,
        binary_format = ENVELOPE_FORMAT,
        "durable Task record uses another envelope format and is held until its lease expires for a binary that reads it; binaries with different envelope formats must not run together, replace all processes in one batch"
    );
}

/// 信封格式可读但无法按本地声明解释时，未达上限前保留租约至自然到期，达到领取上限后结算为失败以进入保留期回收。
pub(super) async fn record(
    shared: &RuntimeShared,
    store: &dyn TaskStore,
    token: TaskLease,
    task_type: &StoredTaskType,
    dead_letter: bool,
) -> Result<Ran, TaskStoreError> {
    let deadline = shared.settings.control_timeout();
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
                name = %task_type.name,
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
