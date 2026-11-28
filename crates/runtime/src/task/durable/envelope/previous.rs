use super::{Envelope, ENVELOPE_FORMAT};
use crate::task::durable::followers::Followers;
use crate::task::{IdempotencyKey, RetryPolicy, TaskAffinity, TaskMode, TaskOrigin};
use bytes::Bytes;
use std::time::SystemTime;

/// 格式 6 执行信封：不含尾部业务检查点进度字段，其余字段及顺序与格式 7 一致。
pub(crate) const PREVIOUS_ENVELOPE_FORMAT: u8 = 6;

/// 格式 5 执行信封：字段结构与格式 6 一致，重试策略不含 `RetryPolicy::steps` 退避步长表。
pub(crate) const RETRY_TABLE_FREE_ENVELOPE_FORMAT: u8 = 5;

#[derive(serde::Serialize, serde::Deserialize)]
struct PreviousEnvelope {
    format: u8,
    mode: TaskMode,
    payload: Bytes,
    origin: TaskOrigin,
    deadline: Option<SystemTime>,
    retry: RetryPolicy,
    idempotency_key: Option<IdempotencyKey>,
    affinity: Option<TaskAffinity>,
    result_limit: usize,
    attempt: u32,
    started: bool,
    handoffs: u8,
    followers: Followers,
    request_id: Option<String>,
}

/// 解码格式 5 或格式 6 信封并填充 `progress` 为 `None`。
pub(super) fn decode(bytes: &[u8]) -> Option<Envelope> {
    let record: PreviousEnvelope = crate::task::codec::decode_bounded(bytes).ok()?;
    let readable = match record.format {
        PREVIOUS_ENVELOPE_FORMAT => true,
        RETRY_TABLE_FREE_ENVELOPE_FORMAT => record.retry.step_table().is_empty(),
        _ => false,
    };
    if !readable {
        return None;
    }
    Some(Envelope {
        format: ENVELOPE_FORMAT,
        mode: record.mode,
        payload: record.payload,
        origin: record.origin,
        deadline: record.deadline,
        retry: record.retry,
        idempotency_key: record.idempotency_key,
        affinity: record.affinity,
        result_limit: record.result_limit,
        attempt: record.attempt,
        started: record.started,
        handoffs: record.handoffs,
        followers: record.followers,
        request_id: record.request_id,
        progress: None,
    })
}

/// 将未携带业务检查点进度的执行信封编码为格式 6。
pub(super) fn encode(envelope: &Envelope, limit: usize) -> Result<Bytes, postcard::Error> {
    let record = PreviousEnvelope {
        format: PREVIOUS_ENVELOPE_FORMAT,
        mode: envelope.mode,
        payload: envelope.payload.clone(),
        origin: envelope.origin.clone(),
        deadline: envelope.deadline,
        retry: envelope.retry,
        idempotency_key: envelope.idempotency_key.clone(),
        affinity: envelope.affinity.clone(),
        result_limit: envelope.result_limit,
        attempt: envelope.attempt,
        started: envelope.started,
        handoffs: envelope.handoffs,
        followers: envelope.followers.clone(),
        request_id: envelope.request_id.clone(),
    };
    crate::task::codec::encode_bounded(&record, limit)
}
