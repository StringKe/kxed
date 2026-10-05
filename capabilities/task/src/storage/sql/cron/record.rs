use super::super::audit::Audit;
use super::{CronAdmission, StoredCronSchedule, TaskStoreError, FORMAT};
use crate::storage::StoredTaskType;
use crate::CronScheduleId;
use sea_orm::QueryResult;

pub(super) const COLUMNS: [&str; 13] = [
    "namespace",
    "id",
    "incarnation",
    "format_version",
    "kind",
    "identity",
    "version",
    "input",
    "fingerprint",
    "first_due",
    "next_due",
    "state",
    "expires",
];

pub(super) fn key(row: &QueryResult) -> Result<(CronScheduleId, [u8; 16]), TaskStoreError> {
    let id = row
        .try_get::<String>("", "id")
        .map_err(|_| TaskStoreError::CorruptRecord)?
        .parse()
        .map_err(|_| TaskStoreError::CorruptRecord)?;
    Ok((id, super::super::record::incarnation(row)?))
}

pub(super) fn decode(row: QueryResult, audit: Audit) -> Result<StoredCronSchedule, TaskStoreError> {
    let corrupt = |_| TaskStoreError::CorruptRecord;
    if row.try_get::<i64>("", "format_version").map_err(corrupt)? != FORMAT {
        return Err(TaskStoreError::CorruptRecord);
    }
    let state = row.try_get::<i64>("", "state").map_err(corrupt)?;
    let next_due = row
        .try_get::<Option<i64>>("", "next_due")
        .map_err(corrupt)?;
    let admission = CronAdmission {
        id: row
            .try_get::<String>("", "id")
            .map_err(corrupt)?
            .parse()
            .map_err(|_| TaskStoreError::CorruptRecord)?,
        task_type: StoredTaskType {
            kind: crate::storage::sql::condition::key_from_column(
                row.try_get::<i64>("", "kind").map_err(corrupt)?,
            ),
            identity: row.try_get("", "identity").map_err(corrupt)?,
            version: u32::try_from(row.try_get::<i64>("", "version").map_err(corrupt)?)
                .map_err(|_| TaskStoreError::CorruptRecord)?,
        },
        input: row.try_get::<Vec<u8>>("", "input").map_err(corrupt)?.into(),
        fingerprint: const_hex::decode_to_array(
            row.try_get::<String>("", "fingerprint").map_err(corrupt)?,
        )
        .map_err(|_| TaskStoreError::CorruptRecord)?,
        first_due_unix_millis: row.try_get("", "first_due").map_err(corrupt)?,
        actor: audit.creator(&row)?,
    };
    admission
        .validate()
        .map_err(|_| TaskStoreError::CorruptRecord)?;
    if !matches!(state, 0..=2)
        || (state == 0) != next_due.is_some()
        || next_due.is_some_and(|next| next < admission.first_due_unix_millis)
    {
        return Err(TaskStoreError::CorruptRecord);
    }
    Ok(StoredCronSchedule {
        admission,
        incarnation: super::super::record::incarnation(&row)?,
        next_due_unix_millis: next_due,
        cancelled: state == 1,
    })
}
