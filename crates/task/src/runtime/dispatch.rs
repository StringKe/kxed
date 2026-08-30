use super::Execution;
use crate::adapter::{RemoteExecuteReply, RemoteExecuteRequest};
use crate::registry::ErasedRunner;
use crate::{TaskContext, TaskRoute, TaskRouteAdapter};
use bytes::Bytes;
use std::sync::Arc;
use std::time::Duration;

pub(super) async fn run(
    adapter: Arc<dyn TaskRouteAdapter>,
    kind: u16,
    runner: Arc<dyn ErasedRunner>,
    payload: Bytes,
    context: TaskContext,
    result_limit: usize,
) -> Result<Execution, ()> {
    if adapter.route() == TaskRoute::Remote {
        return remote(adapter, kind, payload, result_limit).await;
    }
    Ok(runner.execute_normal(payload, context, result_limit).await)
}

async fn remote(
    adapter: Arc<dyn TaskRouteAdapter>,
    kind: u16,
    payload: Bytes,
    result_limit: usize,
) -> Result<Execution, ()> {
    let request = crate::codec::encode_bounded(
        &RemoteExecuteRequest {
            kind,
            result_limit: result_limit as u32,
            payload,
        },
        u32::MAX as usize,
    )
    .map_err(|_| ())?;
    let reply = adapter
        .execute_remote(request, Duration::from_secs(5))
        .await
        .map_err(|_| ())?;
    let decoded: RemoteExecuteReply = crate::codec::decode_bounded(&reply).map_err(|_| ())?;
    Ok(match decoded {
        RemoteExecuteReply::Success(value) => Execution::Success(value),
        RemoteExecuteReply::Business(value) => Execution::Business(value),
        RemoteExecuteReply::Reduce(value) => Execution::Reduce(value),
        RemoteExecuteReply::ResultTooLarge => Execution::ResultTooLarge,
        RemoteExecuteReply::Codec | RemoteExecuteReply::Panic => Execution::Codec,
        RemoteExecuteReply::Lost => return Err(()),
    })
}
