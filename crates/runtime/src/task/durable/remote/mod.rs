#[cfg(test)]
mod golden;
mod observer;
#[cfg(test)]
mod tests;

pub(crate) use observer::{Guarded, RemoteLease};

use crate::task::storage::TaskLease;
use crate::task::{RemoteExecuteRequest, TaskSubmitError, MAX_REMOTE_ENCODED_BYTES};
use bytes::Bytes;

const FENCED_FRAME_VERSION: u8 = 5;

pub(crate) fn encode(
    request: &RemoteExecuteRequest,
    lease: Option<TaskLease>,
) -> Result<Bytes, postcard::Error> {
    match lease {
        // kind 0 不能注册为业务任务，接收端不能把带租约的帧当作无租约任务执行。
        Some(lease) => crate::task::codec::encode_bounded(
            &(0_u8, FENCED_FRAME_VERSION, request, lease),
            MAX_REMOTE_ENCODED_BYTES,
        ),
        None => crate::task::codec::encode_bounded(request, MAX_REMOTE_ENCODED_BYTES),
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
        return crate::task::codec::decode_bounded::<RemoteExecuteRequest>(wire)
            .ok()
            .filter(|request| request.kind != 0)
            .map(|request| (request, None))
            .ok_or(TaskSubmitError::Serialization);
    }
    if wire.get(1) != Some(&FENCED_FRAME_VERSION) {
        return Err(TaskSubmitError::Serialization);
    }
    let (_, _, request, lease): (u8, u8, RemoteExecuteRequest, TaskLease) =
        crate::task::codec::decode_bounded(wire).map_err(|_| TaskSubmitError::Serialization)?;
    if request.task_id != lease.id || lease.generation == 0 {
        return Err(TaskSubmitError::Serialization);
    }
    Ok((request, Some(lease)))
}
