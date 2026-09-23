mod observer;
#[cfg(test)]
mod tests;

pub(crate) use observer::RemoteLease;

use crate::storage::TaskLease;
use crate::{RemoteExecuteRequest, TaskSubmitError, MAX_REMOTE_ENCODED_BYTES};
use bytes::Bytes;

pub(crate) fn encode(
    request: &RemoteExecuteRequest,
    lease: Option<TaskLease>,
) -> Result<Bytes, postcard::Error> {
    match lease {
        // kind 0 不能注册为业务任务，旧接收端不能把带租约的帧当作无租约任务执行。
        Some(lease) => {
            crate::codec::encode_bounded(&(0_u8, 1_u8, request, lease), MAX_REMOTE_ENCODED_BYTES)
        }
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
        return crate::codec::decode_optional_tail(wire)
            .map(|request| (request, None))
            .map_err(|_| TaskSubmitError::Serialization);
    }
    let ((marker, version, request, lease), rest): ((u8, u8, RemoteExecuteRequest, TaskLease), _) =
        postcard::take_from_bytes(wire).map_err(|_| TaskSubmitError::Serialization)?;
    if marker != 0
        || version != 1
        || !rest.is_empty()
        || request.task_id != lease.id
        || lease.generation == 0
    {
        return Err(TaskSubmitError::Serialization);
    }
    Ok((request, Some(lease)))
}
