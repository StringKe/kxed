use super::super::{
    StoredTask, StoredTaskType, TaskAdmission, TaskLease, TaskSnapshot, TaskStoreError,
    MAX_STORED_TASK_BYTES,
};
use super::audit::{self, ActorPair};
use crate::task::storage::{Exclusive, ExclusivePolicy};
use bytes::Bytes;
use fred::types::Value;
use kxed_core::audit::ActorIdKind;
use serde::{Deserialize, Serialize};

/// Task 键是 64 位整数，Lua 的 cjson 把 JSON 数字解成 double，改写记录时会丢精度；与 `due`、`generation` 一样按十进制文本存。
pub(super) mod key_text {
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(key: &u64, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(key)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<u64, D::Error> {
        let text = String::deserialize(deserializer)?;
        text.parse().map_err(serde::de::Error::custom)
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Record {
    pub format: u8,
    pub id: String,
    #[serde(with = "key_text")]
    pub kind: u64,
    pub name: String,
    pub version: u32,
    pub type_hash: String,
    pub fingerprint: String,
    pub idempotency: String,
    pub incarnation: String,
    pub generation: String,
    pub owner: String,
    pub lease_until: u64,
    pub due: String,
    pub state: u8,
    pub expires: String,
    pub scheduled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub graph: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ordinal: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub child_key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub initial_digest: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cron: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub occurrence: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cb: Option<ActorPair>,
    /// `TaskPriority::code`，缺省 0 即 Normal；ready 集合按它分开。
    #[serde(default)]
    pub priority: i8,
    /// 提交时 trace 上下文的十六进制，没有上下文时省略。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trace: Option<String>,
    /// 互斥键；脚本据此在 `:exclusive` 里取占用，没有互斥要求时省略。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exclusive: Option<String>,
    /// `ExclusivePolicy::Skip`：同键已有记录在执行时领出交给调用方结算，而不是留在队列里等。
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub exclusive_skip: bool,
    /// 唯一键摘要的十六进制；接纳脚本据此在 `:unique` 里找同键持有者，清理记录时删掉仍指向它的条目。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unique: Option<String>,
    /// `UniquePolicy::UntilStarted`：持有者开始执行后放行同键新提交。
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unique_started: bool,
    /// 接纳时的窗口毫秒数，只在提交里出现；脚本按服务器时钟换算成 `unique_until` 后删掉它。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unique_period: Option<u64>,
    /// 唯一锁到期的服务器毫秒时间戳（十进制文本）；到期后放行同键新提交，未设窗口时省略。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unique_until: Option<String>,
    /// `UniqueConflict::Replace`：只在提交里出现，值是被取消那条结果的保留毫秒数，脚本取消尚未开始的持有者后删掉它。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unique_replace: Option<u64>,
    /// 持有全局并发名额时是名额集合的声明名，由领取脚本写入，结算与交还时据此让出。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slots: Option<String>,
}

impl Record {
    pub fn new(admission: &TaskAdmission, actor_id: ActorIdKind) -> Result<Self, TaskStoreError> {
        Ok(Self {
            format: 1,
            id: admission.id.to_string(),
            kind: admission.task_type.kind,
            name: admission.task_type.name.clone(),
            version: admission.task_type.version,
            type_hash: declaration(&admission.task_type),
            fingerprint: const_hex::encode(admission.fingerprint),
            idempotency: admission
                .idempotency
                .map(const_hex::encode)
                .unwrap_or_default(),
            incarnation: uuid::Uuid::new_v4().simple().to_string(),
            generation: "0".into(),
            owner: String::new(),
            lease_until: 0,
            due: admission.due_unix_ms.to_string(),
            state: if admission.scheduled { 0 } else { 1 },
            expires: "0".into(),
            scheduled: admission.scheduled,
            parent: None,
            graph: None,
            ordinal: None,
            child_key: None,
            initial_digest: None,
            cron: None,
            occurrence: None,
            cb: Some(audit::pair(&admission.actor, actor_id)?),
            priority: admission.priority.code(),
            trace: admission
                .trace
                .map(|trace| const_hex::encode(trace.to_bytes())),
            exclusive: admission
                .exclusive
                .as_ref()
                .map(|exclusive| exclusive.key().to_owned()),
            exclusive_skip: admission.exclusive.as_ref().is_some_and(Exclusive::skips),
            unique: admission
                .unique
                .map(|unique| const_hex::encode(unique.digest)),
            unique_started: admission
                .unique
                .is_some_and(|unique| unique.policy == crate::task::UniquePolicy::UntilStarted),
            unique_period: admission
                .unique
                .and_then(|unique| unique.period)
                .map(millis)
                .transpose()?,
            unique_until: None,
            unique_replace: admission
                .unique
                .and_then(|unique| unique.replace)
                .map(millis)
                .transpose()?,
            slots: None,
        })
    }

    pub fn task_type(&self) -> Result<StoredTaskType, TaskStoreError> {
        let task_type = StoredTaskType {
            kind: self.kind,
            name: self.name.clone(),
            version: self.version,
        };
        if self.format != 1 || !task_type.is_valid() || self.type_hash != declaration(&task_type) {
            return Err(TaskStoreError::CorruptRecord);
        }
        Ok(task_type)
    }

    fn lease(&self) -> Result<Option<TaskLease>, TaskStoreError> {
        let generation = decimal(&self.generation)?;
        let incarnation = hex(&self.incarnation)?;
        if self.owner.is_empty() {
            if self.lease_until != 0 {
                return Err(TaskStoreError::CorruptRecord);
            }
            return Ok(None);
        }
        if generation == 0 || self.lease_until == 0 || self.state >= 6 {
            return Err(TaskStoreError::CorruptRecord);
        }
        Ok(Some(TaskLease {
            id: self.id.parse().map_err(corrupt)?,
            incarnation,
            owner: hex(&self.owner)?,
            generation,
        }))
    }
}

fn millis(duration: std::time::Duration) -> Result<u64, TaskStoreError> {
    u64::try_from(duration.as_millis()).map_err(corrupt)
}

pub(super) fn declaration(task_type: &StoredTaskType) -> String {
    let mut digest = blake3::Hasher::new_derive_key("kxed.task.redis.declaration.v1");
    digest.update(&task_type.kind.to_le_bytes());
    digest.update(&task_type.version.to_le_bytes());
    digest.update(task_type.name.as_bytes());
    digest.finalize().to_hex().to_string()
}

pub(super) fn decode(value: Value) -> Result<StoredTask, TaskStoreError> {
    let (record, input, result) = parts(value)?;
    decode_parts(&record, input, result).inspect_err(|_| corrupt_record(&record.id))
}

/// 错误值不带 TaskId，损坏记录停掉 dispatcher 后只有这条日志能指出是哪条记录；元数据本身无法解析时 id 也无从得知。
fn corrupt_record(task_id: &str) {
    tracing::error!(
        task_id,
        "stored Task record is corrupt or uses an unsupported format"
    );
}

fn decode_parts(
    record: &Record,
    input: Option<Bytes>,
    result: Option<Bytes>,
) -> Result<StoredTask, TaskStoreError> {
    let task_type = record.task_type()?;
    let status = status(record.state)?;
    let lease = record.lease()?;
    let input = input.ok_or(TaskStoreError::CorruptRecord)?;
    if input.len() > MAX_STORED_TASK_BYTES || status.is_terminal() != result.is_some() {
        return Err(TaskStoreError::CorruptRecord);
    }
    let admission = TaskAdmission {
        id: record.id.parse().map_err(corrupt)?,
        task_type,
        input,
        due_unix_ms: record.due.parse().map_err(corrupt)?,
        scheduled: record.scheduled,
        idempotency: if record.idempotency.is_empty() {
            None
        } else {
            Some(hex(&record.idempotency)?)
        },
        fingerprint: hex(&record.fingerprint)?,
        actor: audit::stored(record.cb.as_ref())?,
        priority: crate::task::TaskPriority::from_code(record.priority.into())
            .ok_or(TaskStoreError::CorruptRecord)?,
        trace: match &record.trace {
            Some(text) => Some(kxed_core::TraceContext::from_bytes(&hex(text)?)),
            None => None,
        },
        exclusive: match &record.exclusive {
            Some(key) => Some(Exclusive::new(key.clone(), policy(record)).map_err(corrupt)?),
            None => None,
        },
        unique: None,
    };
    admission.validate().map_err(corrupt)?;
    Ok(StoredTask {
        admission,
        status,
        result,
        lease,
    })
}

fn policy(record: &Record) -> ExclusivePolicy {
    if record.exclusive_skip {
        ExclusivePolicy::Skip
    } else {
        ExclusivePolicy::Queue
    }
}

pub(super) fn snapshot(value: Value) -> Result<TaskSnapshot, TaskStoreError> {
    let (record, _, result) = parts(value)?;
    snapshot_parts(&record, result).inspect_err(|_| corrupt_record(&record.id))
}

fn snapshot_parts(record: &Record, result: Option<Bytes>) -> Result<TaskSnapshot, TaskStoreError> {
    let status = status(record.state)?;
    if status.is_terminal() != result.is_some() {
        return Err(TaskStoreError::CorruptRecord);
    }
    Ok(TaskSnapshot {
        task_type: record.task_type()?,
        status,
        result,
        lease: record.lease()?,
        settled_generation: if status.is_terminal() {
            Some(decimal(&record.generation)?)
        } else {
            None
        },
    })
}

fn parts(value: Value) -> Result<(Record, Option<Bytes>, Option<Bytes>), TaskStoreError> {
    let (metadata, input, result): (String, Option<Bytes>, Option<Bytes>) =
        value.convert().map_err(corrupt)?;
    if result
        .as_ref()
        .is_some_and(|bytes| bytes.len() > MAX_STORED_TASK_BYTES)
    {
        return Err(TaskStoreError::CorruptRecord);
    }
    let record: Record = serde_json::from_str(&metadata).map_err(corrupt)?;
    decimal(&record.expires)?;
    let due: i64 = record.due.parse().map_err(corrupt)?;
    if due.to_string() != record.due {
        return Err(TaskStoreError::CorruptRecord);
    }
    Ok((record, input, result))
}

pub(super) use super::state::{code, status};

pub(super) fn corrupt<T>(_: T) -> TaskStoreError {
    TaskStoreError::CorruptRecord
}

pub(super) fn decimal(text: &str) -> Result<u64, TaskStoreError> {
    let value: u64 = text.parse().map_err(corrupt)?;
    if value > i64::MAX as u64 || value.to_string() != text {
        return Err(TaskStoreError::CorruptRecord);
    }
    Ok(value)
}

pub(super) fn hex<const N: usize>(text: &str) -> Result<[u8; N], TaskStoreError> {
    if text.len() != N * 2
        || !text
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    {
        return Err(TaskStoreError::CorruptRecord);
    }
    const_hex::decode_to_array(text).map_err(corrupt)
}
