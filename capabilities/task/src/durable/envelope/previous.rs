use super::{Envelope, ENVELOPE_FORMAT};
use crate::durable::followers::Followers;
use crate::{IdempotencyKey, RetryPolicy, TaskAffinity, TaskMode, TaskOrigin};
use bytes::Bytes;
use std::time::SystemTime;

/// 前一个信封格式：比本格式少末尾的业务进度，其余字段与次序相同。
pub(crate) const PREVIOUS_ENVELOPE_FORMAT: u8 = 6;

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

/// 读出后按本格式持有：缺的业务进度取 `None`，下一次检查点或结算写回本格式。
pub(super) fn decode(bytes: &[u8]) -> Option<Envelope> {
    let record: PreviousEnvelope = crate::codec::decode_bounded(bytes).ok()?;
    if record.format != PREVIOUS_ENVELOPE_FORMAT {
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

#[cfg(any(test, feature = "fuzz"))]
pub(super) fn encode(envelope: &Envelope) -> Bytes {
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
    crate::codec::encode_bounded(&record, crate::storage::MAX_STORED_TASK_BYTES)
        .expect("a valid envelope fits the previous format")
}
