use crate::metrics::{RemoteExecuteOutcome, TaskMetrics};
use crate::registry::ErasedRunner;
use crate::runtime::Execution;
use crate::{RemoteExecuteError, RemoteExecuteReply, RemoteExecuteRequest, RemoteRejection};
use crate::{TaskAffinity, TaskContext, TaskRoute, TaskRouteAdapter};
use bytes::Bytes;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::time::Instant;

/// 一次 attempt 的执行结局。远端瞬时不可用不出现在这里：`run` 已经在同一
/// attempt 内回落本机执行，因此调用方只需要区分「有结果」「panic」「结果未知」。
pub(in crate::runtime) enum Dispatched {
    Execution(Execution),
    Panic,
    /// 请求已经交给传输层但结果未知：按 attempt 超时收尾，交给 `RetryPolicy`，
    /// 不折成终态 `Lost`。
    Indeterminate,
    /// 亲和目标停机或不可达，handler 没跑或被接收端停机打断：不是任务自己的失败，
    /// 持久任务不计 attempt、放回存储交给其他进程；内存任务仍按 attempt 超时收尾。
    Unreachable,
    /// 本机无 execution 资格且远端没接手：配置性失败，重试不会自愈。
    NoExecutor,
}

/// 优先用单次 attempt 的超时预算，其次用整体 execution 剩余时间，
/// 都没有声明时才回落到 settings 的 remote_execute_deadline 默认值。
pub(in crate::runtime) fn remote_deadline(
    now: Instant,
    deadline: Option<Instant>,
    attempt_timeout: Option<Duration>,
    default: Duration,
) -> Duration {
    attempt_timeout
        .or_else(|| deadline.map(|deadline| deadline.saturating_duration_since(now)))
        .unwrap_or(default)
}

pub(in crate::runtime) struct Dispatch {
    pub adapter: Arc<dyn TaskRouteAdapter>,
    pub kind: u16,
    pub runner: Arc<dyn ErasedRunner>,
    pub payload: Bytes,
    pub affinity: Option<TaskAffinity>,
    pub context: TaskContext,
    pub result_limit: usize,
    pub remote_deadline: Duration,
    pub attempt_timeout: Option<Duration>,
    pub metrics: Arc<TaskMetrics>,
    pub lease: Option<crate::storage::TaskLease>,
}

pub(in crate::runtime) async fn run(dispatch: Dispatch) -> Dispatched {
    let route = if dispatch.lease.is_some() && dispatch.affinity.is_none() {
        // SQL 领取已经完成跨实例分配，普通任务不再转发并占用第二份执行额度。
        TaskRoute::Local
    } else {
        dispatch.adapter.route(dispatch.affinity.as_ref())
    };
    dispatch.metrics.record_route(route.is_remote());
    if route.is_remote() {
        match remote(&dispatch, route == TaskRoute::Affine).await {
            Some(attempt) => {
                dispatch.metrics.record_remote_execute(attempt.outcome);
                return attempt.dispatched;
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

/// 一次远端 attempt 的结局与它对应的 metric 标签。两者分开是因为
/// `AffinityUnavailable` 与超时都按 `Indeterminate` 收尾，却必须分别计数。
struct RemoteAttempt {
    dispatched: Dispatched,
    outcome: RemoteExecuteOutcome,
}

impl RemoteAttempt {
    fn new(dispatched: Dispatched) -> Self {
        let outcome = match dispatched {
            Dispatched::Execution(_) => RemoteExecuteOutcome::Executed,
            Dispatched::Panic => RemoteExecuteOutcome::Panic,
            Dispatched::Indeterminate | Dispatched::Unreachable => {
                RemoteExecuteOutcome::Indeterminate
            }
            Dispatched::NoExecutor => RemoteExecuteOutcome::NoExecutor,
        };
        Self {
            dispatched,
            outcome,
        }
    }

    /// 目标拒绝（容量、schema、runner 缺失）可能长期存在，仍消耗 attempt；只有停机与不可达交给其他进程。
    fn affinity_unavailable(unreachable: bool) -> Self {
        Self {
            dispatched: if unreachable {
                Dispatched::Unreachable
            } else {
                Dispatched::Indeterminate
            },
            outcome: RemoteExecuteOutcome::AffinityUnavailable,
        }
    }
}

/// 「远端确定没有跑过 handler」的唯一出口：本机有 execution 资格时返回 `None`
/// 让调用方在同一 attempt 内本机执行；没有资格时不回落，直接终局 `NoExecutor`。
fn fallback(dispatch: &Dispatch, affine: bool, unreachable: bool) -> Option<RemoteAttempt> {
    if affine {
        Some(RemoteAttempt::affinity_unavailable(unreachable))
    } else if dispatch.adapter.local_execution_allowed() {
        None
    } else {
        Some(RemoteAttempt::new(Dispatched::NoExecutor))
    }
}

/// `None` 表示「远端确定没有执行」，调用方回落本机。
async fn remote(dispatch: &Dispatch, affine: bool) -> Option<RemoteAttempt> {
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
        affinity: dispatch.affinity.clone(),
        actor: Some(context.actor().clone()),
        attempt_deadline_unix_millis: dispatch
            .attempt_timeout
            .and_then(|timeout| SystemTime::now().checked_add(timeout))
            .and_then(unix_millis),
    };
    let Ok(wire) = crate::durable::remote::encode(&request, dispatch.lease) else {
        return fallback(dispatch, affine, false);
    };
    let reply = match dispatch
        .adapter
        .execute_remote(wire, dispatch.remote_deadline, dispatch.affinity.clone())
        .await
    {
        Ok(reply) => reply,
        Err(RemoteExecuteError::NotAttempted) => return fallback(dispatch, affine, true),
        Err(RemoteExecuteError::LocalOwner) => return fallback(dispatch, false, true),
        Err(RemoteExecuteError::Indeterminate) => {
            return Some(RemoteAttempt::new(Dispatched::Indeterminate))
        }
        Err(RemoteExecuteError::Panic) => return Some(RemoteAttempt::new(Dispatched::Panic)),
        Err(RemoteExecuteError::NoExecutor) => {
            return Some(RemoteAttempt::new(Dispatched::NoExecutor))
        }
        // 亲和目标打不通不回落本机：本机多半没有这个 key 的实体，
        // 在这里跑 handler 等于把亲和当成不存在。
        Err(RemoteExecuteError::AffinityUnavailable) => {
            return Some(RemoteAttempt::affinity_unavailable(true))
        }
    };
    // 收到应答本身就证明远端 handler 已经跑过：解不开只说明两侧 wire 分叉，
    // 结果未知，绝不能在同一 attempt 内本机重跑一次副作用。
    let Ok(decoded) = crate::codec::decode_bounded::<RemoteExecuteReply>(&reply) else {
        return Some(RemoteAttempt::new(Dispatched::Indeterminate));
    };
    Some(RemoteAttempt::new(match decoded {
        RemoteExecuteReply::Success(value) => Dispatched::Execution(Execution::Success(value)),
        RemoteExecuteReply::Business(value) => Dispatched::Execution(Execution::Business(value)),
        RemoteExecuteReply::Reduce(value) => Dispatched::Execution(Execution::Reduce(value)),
        RemoteExecuteReply::ResultTooLarge => Dispatched::Execution(Execution::ResultTooLarge),
        RemoteExecuteReply::Codec => Dispatched::Execution(Execution::Codec),
        RemoteExecuteReply::Panic => Dispatched::Panic,
        RemoteExecuteReply::Aborted => Dispatched::Indeterminate,
        RemoteExecuteReply::Interrupted => Dispatched::Unreachable,
        RemoteExecuteReply::Rejected(rejection) => {
            return fallback(dispatch, affine, rejection == RemoteRejection::Closed)
        }
    }))
}

fn unix_millis(time: SystemTime) -> Option<u64> {
    u64::try_from(time.duration_since(UNIX_EPOCH).ok()?.as_millis()).ok()
}
