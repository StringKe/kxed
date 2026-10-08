#[cfg(test)]
mod golden;
mod observer;
#[cfg(test)]
mod tests;

pub(crate) use observer::{Guarded, RemoteLease};

use crate::storage::TaskLease;
use crate::{IdempotencyKey, TaskAffinity, TaskId, TaskOrigin};
use crate::{RemoteExecuteRequest, TaskSubmitError, MAX_REMOTE_ENCODED_BYTES};
use bytes::Bytes;
use serde::de::DeserializeOwned;

const FENCED_FRAME_VERSION: u8 = 4;

pub(crate) fn encode(
    request: &RemoteExecuteRequest,
    lease: Option<TaskLease>,
) -> Result<Bytes, postcard::Error> {
    match lease {
        // kind 0 不能注册为业务任务，旧接收端不能把带租约的帧当作无租约任务执行。
        Some(lease) => crate::codec::encode_bounded(
            &(0_u8, FENCED_FRAME_VERSION, request, lease),
            MAX_REMOTE_ENCODED_BYTES,
        ),
        None => crate::codec::encode_bounded(request, MAX_REMOTE_ENCODED_BYTES),
    }
}

pub(crate) fn decode(
    wire: &[u8],
) -> Result<(RemoteExecuteRequest, Option<TaskLease>), TaskSubmitError> {
    if wire.len() > MAX_REMOTE_ENCODED_BYTES {
        return Err(TaskSubmitError::Serialization);
    }
    if wire.first() != Some(&0) {
        // kind 0 的规范编码首字节是 0，只能是 fenced 帧；冗长 varint 写出的 kind 0 无租约帧重编码后会变成另一种帧。
        return crate::codec::decode_optional_tail::<RemoteExecuteRequest>(wire)
            .ok()
            .filter(|request| request.kind != 0)
            .map(|request| (request, None))
            .ok_or(TaskSubmitError::Serialization);
    }
    let (request, lease) = match wire.get(1).copied() {
        Some(FENCED_FRAME_VERSION) => fenced::<RemoteExecuteRequest>(wire)?,
        // 滚动升级期旧 coordinator 的帧：版本 3 没有 trace，版本 2 也没有 attempt 期限，版本 1 也没有操作者，接收端按 `system` 执行。
        Some(3) => {
            let (request, lease) = fenced::<RequestV3>(wire)?;
            (request.into(), lease)
        }
        Some(2) => {
            let (request, lease) = fenced::<RequestV2>(wire)?;
            (request.into(), lease)
        }
        Some(1) => {
            let (request, lease) = fenced::<RequestV1>(wire)?;
            (RequestV2::from(request).into(), lease)
        }
        _ => return Err(TaskSubmitError::Serialization),
    };
    if request.task_id != lease.id || lease.generation == 0 {
        return Err(TaskSubmitError::Serialization);
    }
    Ok((request, Some(lease)))
}

fn fenced<R: DeserializeOwned>(wire: &[u8]) -> Result<(R, TaskLease), TaskSubmitError> {
    let ((_, _, request, lease), rest): ((u8, u8, R, TaskLease), _) =
        postcard::take_from_bytes(wire).map_err(|_| TaskSubmitError::Serialization)?;
    if !rest.is_empty() {
        return Err(TaskSubmitError::Serialization);
    }
    Ok((request, lease))
}

#[derive(serde::Deserialize)]
struct RequestV1 {
    kind: u64,
    identity: String,
    version: u32,
    task_id: TaskId,
    attempt: u32,
    origin: TaskOrigin,
    context_deadline_unix_millis: Option<u64>,
    idempotency_key: Option<IdempotencyKey>,
    result_limit: u32,
    payload: Bytes,
    affinity: Option<TaskAffinity>,
}

#[derive(serde::Deserialize)]
struct RequestV2 {
    kind: u64,
    identity: String,
    version: u32,
    task_id: TaskId,
    attempt: u32,
    origin: TaskOrigin,
    context_deadline_unix_millis: Option<u64>,
    idempotency_key: Option<IdempotencyKey>,
    result_limit: u32,
    payload: Bytes,
    affinity: Option<TaskAffinity>,
    #[serde(with = "kxed_core::audit::actor_wire")]
    actor: Option<kxed_core::audit::Actor>,
}

impl From<RequestV1> for RequestV2 {
    fn from(request: RequestV1) -> Self {
        Self {
            kind: request.kind,
            identity: request.identity,
            version: request.version,
            task_id: request.task_id,
            attempt: request.attempt,
            origin: request.origin,
            context_deadline_unix_millis: request.context_deadline_unix_millis,
            idempotency_key: request.idempotency_key,
            result_limit: request.result_limit,
            payload: request.payload,
            affinity: request.affinity,
            actor: None,
        }
    }
}

#[derive(serde::Deserialize)]
struct RequestV3 {
    kind: u64,
    identity: String,
    version: u32,
    task_id: TaskId,
    attempt: u32,
    origin: TaskOrigin,
    context_deadline_unix_millis: Option<u64>,
    idempotency_key: Option<IdempotencyKey>,
    result_limit: u32,
    payload: Bytes,
    affinity: Option<TaskAffinity>,
    #[serde(with = "kxed_core::audit::actor_wire")]
    actor: Option<kxed_core::audit::Actor>,
    attempt_deadline_unix_millis: Option<u64>,
}

impl From<RequestV2> for RequestV3 {
    fn from(request: RequestV2) -> Self {
        Self {
            kind: request.kind,
            identity: request.identity,
            version: request.version,
            task_id: request.task_id,
            attempt: request.attempt,
            origin: request.origin,
            context_deadline_unix_millis: request.context_deadline_unix_millis,
            idempotency_key: request.idempotency_key,
            result_limit: request.result_limit,
            payload: request.payload,
            affinity: request.affinity,
            actor: request.actor,
            attempt_deadline_unix_millis: None,
        }
    }
}

impl From<RequestV2> for RemoteExecuteRequest {
    fn from(request: RequestV2) -> Self {
        RequestV3::from(request).into()
    }
}

impl From<RequestV3> for RemoteExecuteRequest {
    fn from(request: RequestV3) -> Self {
        Self {
            kind: request.kind,
            identity: request.identity,
            version: request.version,
            task_id: request.task_id,
            attempt: request.attempt,
            origin: request.origin,
            context_deadline_unix_millis: request.context_deadline_unix_millis,
            idempotency_key: request.idempotency_key,
            result_limit: request.result_limit,
            payload: request.payload,
            affinity: request.affinity,
            actor: request.actor,
            attempt_deadline_unix_millis: request.attempt_deadline_unix_millis,
            trace: None,
        }
    }
}
