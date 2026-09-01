use super::Execution;
use crate::adapter::{RemoteExecuteReply, RemoteExecuteRequest};
use crate::registry::ErasedRunner;
use crate::{TaskContext, TaskRoute, TaskRouteAdapter};
use bytes::Bytes;
use std::sync::Arc;
use std::time::Duration;
use tokio::time::Instant;

/// 优先用单次 attempt 的超时预算，其次用整体 execution 剩余时间，
/// 都没有声明时才回落到 settings 的 remote_execute_deadline 默认值。
pub(super) fn remote_deadline(
    now: Instant,
    deadline: Option<Instant>,
    attempt_timeout: Option<Duration>,
    default: Duration,
) -> Duration {
    attempt_timeout
        .or_else(|| deadline.map(|deadline| deadline.saturating_duration_since(now)))
        .unwrap_or(default)
}

pub(super) async fn run(
    adapter: Arc<dyn TaskRouteAdapter>,
    kind: u16,
    runner: Arc<dyn ErasedRunner>,
    payload: Bytes,
    context: TaskContext,
    result_limit: usize,
    remote_deadline: Duration,
) -> Result<Execution, ()> {
    if adapter.route() == TaskRoute::Remote {
        return remote(adapter, kind, payload, result_limit, remote_deadline).await;
    }
    Ok(runner.execute_normal(payload, context, result_limit).await)
}

async fn remote(
    adapter: Arc<dyn TaskRouteAdapter>,
    kind: u16,
    payload: Bytes,
    result_limit: usize,
    remote_deadline: Duration,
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
        .execute_remote(request, remote_deadline)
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
