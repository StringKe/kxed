use super::audit::{self, ActorPair};
use super::record::{corrupt, decimal, declaration, hex};
use crate::storage::{
    CronAdmission, StoredCronSchedule, StoredTaskType, TaskStoreError, MAX_STORED_TASK_BYTES,
};
use crate::CronScheduleId;
use bytes::Bytes;
use fred::types::Value;
use serde::{Deserialize, Serialize};

/// 计划 hash 的 `a` 字段；这里只取注册者，其余审计值只写不读。
#[derive(Deserialize)]
struct CronAudit {
    cb: Option<ActorPair>,
}

#[derive(Serialize, Deserialize)]
pub(super) struct CronRecord {
    format: u8,
    id: String,
    #[serde(with = "super::record::key_text")]
    kind: u64,
    identity: String,
    version: u32,
    type_hash: String,
    fingerprint: String,
    incarnation: String,
    first_due: String,
    next_due: String,
    state: u8,
    expires: String,
}

impl CronRecord {
    pub fn new(schedule: &CronAdmission) -> Self {
        Self {
            format: 1,
            id: schedule.id.to_string(),
            kind: schedule.task_type.kind,
            identity: schedule.task_type.identity.clone(),
            version: schedule.task_type.version,
            type_hash: declaration(&schedule.task_type),
            fingerprint: const_hex::encode(schedule.fingerprint),
            incarnation: uuid::Uuid::new_v4().simple().to_string(),
            first_due: schedule.first_due_unix_millis.to_string(),
            next_due: schedule.first_due_unix_millis.to_string(),
            state: 0,
            expires: "0".into(),
        }
    }
}

#[derive(Deserialize)]
struct CronKey {
    id: String,
    incarnation: String,
}

/// 从解码失败的扫描应答里只取 `(id, incarnation)`，runtime 据此按行排除，不让一行拖停整次扫描。
pub(super) fn key(value: Value) -> Result<(CronScheduleId, [u8; 16]), TaskStoreError> {
    let (json, _, _): (String, Value, Value) = value.convert().map_err(corrupt)?;
    let key: CronKey = serde_json::from_str(&json).map_err(corrupt)?;
    parse_key(&key.id, &key.incarnation)
}

pub(super) fn parse_key(
    id: &str,
    incarnation: &str,
) -> Result<(CronScheduleId, [u8; 16]), TaskStoreError> {
    Ok((id.parse().map_err(corrupt)?, hex(incarnation)?))
}

pub(super) fn decode(value: Value) -> Result<StoredCronSchedule, TaskStoreError> {
    let (json, input, audit_json): (String, Bytes, Option<String>) =
        value.convert().map_err(corrupt)?;
    let record: CronRecord = serde_json::from_str(&json).map_err(corrupt)?;
    let creator = match audit_json {
        Some(text) => {
            serde_json::from_str::<CronAudit>(&text)
                .map_err(corrupt)?
                .cb
        }
        None => None,
    };
    let task_type = StoredTaskType {
        kind: record.kind,
        identity: record.identity,
        version: record.version,
    };
    let admission = CronAdmission {
        id: record.id.parse().map_err(corrupt)?,
        task_type,
        input,
        fingerprint: hex(&record.fingerprint)?,
        first_due_unix_millis: i64::try_from(decimal(&record.first_due)?).map_err(corrupt)?,
        actor: audit::stored(creator.as_ref())?,
    };
    admission.validate().map_err(corrupt)?;
    let next_due_unix_millis = if record.next_due.is_empty() {
        None
    } else {
        Some(i64::try_from(decimal(&record.next_due)?).map_err(corrupt)?)
    };
    if record.format != 1
        || record.type_hash != declaration(&admission.task_type)
        || record.state > 2
        || (record.state == 0) != next_due_unix_millis.is_some()
        || admission.input.len() > MAX_STORED_TASK_BYTES
    {
        return Err(TaskStoreError::CorruptRecord);
    }
    decimal(&record.expires)?;
    Ok(StoredCronSchedule {
        admission,
        incarnation: hex(&record.incarnation)?,
        next_due_unix_millis,
        cancelled: record.state == 1,
    })
}
