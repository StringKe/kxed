use super::audit::Audit;
use super::{
    StoredTask, TaskAdmission, TaskLease, TaskSnapshot, TaskStatus, TaskStoreError, FORMAT,
};
use crate::task::storage::{Exclusive, ExclusivePolicy, StoredTaskType, MAX_STORED_TASK_BYTES};
use crate::task::TaskId;
use kxed_core::trace::TRACE_CONTEXT_LEN;
use kxed_core::TraceContext;
use sea_orm::QueryResult;

pub(super) const COLUMNS: [&str; 22] = [
    "id",
    "incarnation",
    "format_version",
    "kind",
    "name",
    "version",
    "input",
    "due_unix_ms",
    "scheduled",
    "state",
    "idempotency",
    "fingerprint",
    "generation",
    "owner",
    "lease_until",
    "result",
    "expires",
    "namespace",
    "priority",
    "trace_parent",
    "exclusive_key",
    "exclusive_mode",
];

/// `priority` 列取值，按领取先后升序。
pub(super) const PRIORITY_CODES: [i64; 3] = [
    crate::task::TaskPriority::High.code() as i64,
    crate::task::TaskPriority::Normal.code() as i64,
    crate::task::TaskPriority::Low.code() as i64,
];

pub(super) const SNAPSHOT_COLUMNS: [&str; 10] = [
    "id",
    "incarnation",
    "format_version",
    "kind",
    "name",
    "version",
    "state",
    "generation",
    "owner",
    "result",
];

/// 行必须同时选出 `audit::CREATOR`，提交者从 created_by_* 读回。
pub(super) fn decode(row: QueryResult, audit: Audit) -> Result<StoredTask, TaskStoreError> {
    decode_row(&row, audit).inspect_err(|_| corrupt_row(&row))
}

pub(super) fn snapshot(row: &QueryResult) -> Result<TaskSnapshot, TaskStoreError> {
    snapshot_row(row).inspect_err(|_| corrupt_row(row))
}

/// 错误值本身不带 TaskId，只有这条日志能指出要修复哪一行。
pub(super) fn corrupt_row(row: &QueryResult) {
    let task_id = row.try_get::<String>("", "id").unwrap_or_default();
    tracing::error!(
        task_id,
        "stored Task record is corrupt or uses an unsupported format"
    );
}

fn decode_row(row: &QueryResult, audit: Audit) -> Result<StoredTask, TaskStoreError> {
    let corrupt = |_| TaskStoreError::CorruptRecord;
    let snapshot = snapshot_row(row)?;
    let idempotency = row
        .try_get::<Option<String>>("", "idempotency")
        .map_err(corrupt)?
        .map(const_hex::decode_to_array)
        .transpose()
        .map_err(|_| TaskStoreError::CorruptRecord)?;
    let fingerprint =
        const_hex::decode_to_array(row.try_get::<String>("", "fingerprint").map_err(corrupt)?)
            .map_err(|_| TaskStoreError::CorruptRecord)?;
    let scheduled = match row.try_get::<i64>("", "scheduled").map_err(corrupt)? {
        0 => false,
        1 => true,
        _ => return Err(TaskStoreError::CorruptRecord),
    };
    let admission = TaskAdmission {
        id: task_id(row)?,
        task_type: snapshot.task_type,
        input: row.try_get::<Vec<u8>>("", "input").map_err(corrupt)?.into(),
        due_unix_ms: row.try_get("", "due_unix_ms").map_err(corrupt)?,
        scheduled,
        idempotency,
        fingerprint,
        actor: audit.creator(row)?,
        priority: crate::task::TaskPriority::from_code(
            row.try_get("", "priority").map_err(corrupt)?,
        )
        .ok_or(TaskStoreError::CorruptRecord)?,
        trace: trace(row)?,
        exclusive: exclusive(row)?,
        unique: None,
    };
    admission
        .validate()
        .map_err(|_| TaskStoreError::CorruptRecord)?;
    Ok(StoredTask {
        admission,
        status: snapshot.status,
        result: snapshot.result,
        lease: snapshot.lease,
    })
}

fn snapshot_row(row: &QueryResult) -> Result<TaskSnapshot, TaskStoreError> {
    let corrupt = |_| TaskStoreError::CorruptRecord;
    if row.try_get::<i64>("", "format_version").map_err(corrupt)? != FORMAT {
        return Err(TaskStoreError::CorruptRecord);
    }
    let task_type = StoredTaskType {
        kind: super::condition::key_from_column(row.try_get::<i64>("", "kind").map_err(corrupt)?),
        name: row.try_get("", "name").map_err(corrupt)?,
        version: u32::try_from(row.try_get::<i64>("", "version").map_err(corrupt)?)
            .map_err(|_| TaskStoreError::CorruptRecord)?,
    };
    if !task_type.is_valid() {
        return Err(TaskStoreError::CorruptRecord);
    }
    let owner = row
        .try_get::<Option<String>>("", "owner")
        .map_err(corrupt)?
        .map(const_hex::decode_to_array)
        .transpose()
        .map_err(|_| TaskStoreError::CorruptRecord)?;
    let generation = u64::try_from(row.try_get::<i64>("", "generation").map_err(corrupt)?)
        .map_err(|_| TaskStoreError::CorruptRecord)?;
    let status = status(row.try_get("", "state").map_err(corrupt)?)?;
    let result = row
        .try_get::<Option<Vec<u8>>>("", "result")
        .map_err(corrupt)?
        .map(bytes::Bytes::from);
    let running = matches!(
        status,
        TaskStatus::Running
            | TaskStatus::Mapping
            | TaskStatus::WaitingChildren
            | TaskStatus::Reducing
    );
    if status.is_terminal() != result.is_some()
        || (running && owner.is_none())
        || (status.is_terminal() && owner.is_some())
        || (owner.is_some() && generation == 0)
        || result
            .as_ref()
            .is_some_and(|result| result.len() > MAX_STORED_TASK_BYTES)
    {
        return Err(TaskStoreError::CorruptRecord);
    }
    let id = task_id(row)?;
    let incarnation = incarnation(row)?;
    Ok(TaskSnapshot {
        task_type,
        status,
        result,
        settled_generation: status.is_terminal().then_some(generation),
        lease: owner.map(|owner| TaskLease {
            id,
            incarnation,
            owner,
            generation,
        }),
    })
}

fn trace(row: &QueryResult) -> Result<Option<TraceContext>, TaskStoreError> {
    let Some(bytes) = row
        .try_get::<Option<Vec<u8>>>("", "trace_parent")
        .map_err(|_| TaskStoreError::CorruptRecord)?
    else {
        return Ok(None);
    };
    let bytes = <[u8; TRACE_CONTEXT_LEN]>::try_from(bytes.as_slice())
        .map_err(|_| TaskStoreError::CorruptRecord)?;
    Ok(Some(TraceContext::from_bytes(&bytes)))
}

fn exclusive(row: &QueryResult) -> Result<Option<Exclusive>, TaskStoreError> {
    let corrupt = |_| TaskStoreError::CorruptRecord;
    let Some(key) = row
        .try_get::<Option<String>>("", "exclusive_key")
        .map_err(corrupt)?
    else {
        return Ok(None);
    };
    let policy = match row.try_get::<i64>("", "exclusive_mode").map_err(corrupt)? {
        0 => ExclusivePolicy::Queue,
        1 => ExclusivePolicy::Skip,
        _ => return Err(TaskStoreError::CorruptRecord),
    };
    Exclusive::new(key, policy)
        .map(Some)
        .map_err(|_| TaskStoreError::CorruptRecord)
}

/// 记录上的互斥键与处置方式两列；没有互斥要求时键为 NULL。
pub(super) fn exclusive_values(exclusive: Option<&Exclusive>) -> (Option<String>, i64) {
    (
        exclusive.map(|exclusive| exclusive.key().to_owned()),
        i64::from(exclusive.is_some_and(Exclusive::skips)),
    )
}

pub(super) fn trace_value(trace: Option<TraceContext>) -> Option<Vec<u8>> {
    trace.map(|trace| trace.to_bytes().to_vec())
}

pub(super) fn task_id(row: &QueryResult) -> Result<TaskId, TaskStoreError> {
    row.try_get::<String>("", "id")
        .map_err(|_| TaskStoreError::CorruptRecord)?
        .parse()
        .map_err(|_| TaskStoreError::CorruptRecord)
}

pub(super) fn incarnation(row: &QueryResult) -> Result<[u8; 16], TaskStoreError> {
    let value = row
        .try_get::<String>("", "incarnation")
        .map_err(|_| TaskStoreError::CorruptRecord)?;
    const_hex::decode_to_array(value).map_err(|_| TaskStoreError::CorruptRecord)
}

/// 终态的状态码区间，含死信 11。
pub(super) const TERMINAL_STATES: std::ops::Range<i64> = 6..12;
pub(super) const UNFINISHED_STATES: std::ops::Range<i64> = 0..6;
/// Scheduled 与 Queued：还没被领取、没有开始执行。
pub(super) const PENDING_STATES: std::ops::Range<i64> = 0..2;

pub(super) fn code(status: TaskStatus) -> i64 {
    match status {
        TaskStatus::Scheduled => 0,
        TaskStatus::Queued => 1,
        TaskStatus::Running => 2,
        TaskStatus::Mapping => 3,
        TaskStatus::WaitingChildren => 4,
        TaskStatus::Reducing => 5,
        TaskStatus::Succeeded => 6,
        TaskStatus::Failed => 7,
        TaskStatus::Cancelled => 8,
        TaskStatus::DeadlineExceeded => 9,
        TaskStatus::Lost => 10,
        TaskStatus::Dead => 11,
    }
}

pub(super) fn status(code: i64) -> Result<TaskStatus, TaskStoreError> {
    match code {
        0 => Ok(TaskStatus::Scheduled),
        1 => Ok(TaskStatus::Queued),
        2 => Ok(TaskStatus::Running),
        3 => Ok(TaskStatus::Mapping),
        4 => Ok(TaskStatus::WaitingChildren),
        5 => Ok(TaskStatus::Reducing),
        6 => Ok(TaskStatus::Succeeded),
        7 => Ok(TaskStatus::Failed),
        8 => Ok(TaskStatus::Cancelled),
        9 => Ok(TaskStatus::DeadlineExceeded),
        10 => Ok(TaskStatus::Lost),
        11 => Ok(TaskStatus::Dead),
        _ => Err(TaskStoreError::CorruptRecord),
    }
}
