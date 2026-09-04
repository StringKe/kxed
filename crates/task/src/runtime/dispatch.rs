use super::Execution;
use crate::adapter::{RemoteExecuteError, RemoteExecuteReply, RemoteExecuteRequest};
use crate::metrics::{RemoteExecuteOutcome, TaskMetrics};
use crate::registry::ErasedRunner;
use crate::{TaskContext, TaskRoute, TaskRouteAdapter, MAX_REMOTE_ENCODED_BYTES};
use bytes::Bytes;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::time::Instant;

/// 一次 attempt 的执行结局。远端瞬时不可用不出现在这里：`run` 已经在同一
/// attempt 内回落本机执行，因此调用方只需要区分「有结果」「panic」「结果未知」。
pub(super) enum Dispatched {
    Execution(Execution),
    Panic,
    /// 请求已经交给传输层但结果未知：按 attempt 超时收尾，交给 `RetryPolicy`，
    /// 不折成终态 `Lost`。
    Indeterminate,
}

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

pub(super) struct Dispatch {
    pub adapter: Arc<dyn TaskRouteAdapter>,
    pub kind: u16,
    pub runner: Arc<dyn ErasedRunner>,
    pub payload: Bytes,
    pub context: TaskContext,
    pub result_limit: usize,
    pub remote_deadline: Duration,
    pub metrics: Arc<TaskMetrics>,
}

pub(super) async fn run(dispatch: Dispatch) -> Dispatched {
    if dispatch.adapter.route() == TaskRoute::Remote {
        match remote(&dispatch).await {
            Some(dispatched) => {
                dispatch.metrics.record_remote_execute(match dispatched {
                    Dispatched::Execution(_) => RemoteExecuteOutcome::Executed,
                    Dispatched::Panic => RemoteExecuteOutcome::Panic,
                    Dispatched::Indeterminate => RemoteExecuteOutcome::Indeterminate,
                });
                return dispatched;
            }
            // 远端确定没有跑过 handler：同一 attempt 内本机执行，
            // 让 N>1 的瞬时不可用只影响选路而不影响这次调用的结局。
            None => dispatch
                .metrics
                .record_remote_execute(RemoteExecuteOutcome::Fallback),
        }
    }
    Dispatched::Execution(
        dispatch
            .runner
            .execute_normal(dispatch.payload, dispatch.context, dispatch.result_limit)
            .await,
    )
}

/// `None` 表示「远端确定没有执行」，调用方回落本机。
async fn remote(dispatch: &Dispatch) -> Option<Dispatched> {
    let context = &dispatch.context;
    let request = RemoteExecuteRequest {
        kind: dispatch.kind,
        identity: dispatch.runner.identity().to_owned(),
        version: dispatch.runner.version(),
        task_id: context.id(),
        attempt: context.attempt(),
        origin: context.origin().clone(),
        context_deadline_unix_millis: context.deadline().and_then(unix_millis),
        idempotency_key: context.idempotency_key().cloned(),
        result_limit: dispatch.result_limit.min(u32::MAX as usize) as u32,
        payload: dispatch.payload.clone(),
    };
    let wire = crate::codec::encode_bounded(&request, MAX_REMOTE_ENCODED_BYTES).ok()?;
    let reply = match dispatch
        .adapter
        .execute_remote(wire, dispatch.remote_deadline)
        .await
    {
        Ok(reply) => reply,
        Err(RemoteExecuteError::NotAttempted) => return None,
        Err(RemoteExecuteError::Indeterminate) => return Some(Dispatched::Indeterminate),
        Err(RemoteExecuteError::Panic) => return Some(Dispatched::Panic),
    };
    let decoded: RemoteExecuteReply = crate::codec::decode_bounded(&reply).ok()?;
    Some(match decoded {
        RemoteExecuteReply::Success(value) => Dispatched::Execution(Execution::Success(value)),
        RemoteExecuteReply::Business(value) => Dispatched::Execution(Execution::Business(value)),
        RemoteExecuteReply::Reduce(value) => Dispatched::Execution(Execution::Reduce(value)),
        RemoteExecuteReply::ResultTooLarge => Dispatched::Execution(Execution::ResultTooLarge),
        RemoteExecuteReply::Codec => Dispatched::Execution(Execution::Codec),
        RemoteExecuteReply::Panic => Dispatched::Panic,
        RemoteExecuteReply::Rejected(_) => return None,
    })
}

fn unix_millis(time: SystemTime) -> Option<u64> {
    u64::try_from(time.duration_since(UNIX_EPOCH).ok()?.as_millis()).ok()
}
