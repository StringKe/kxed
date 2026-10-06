use super::TaskService;
use crate::context::Cancellation;
use crate::durable::remote::{Guarded, RemoteLease};
use crate::registry::ErasedRunner;
use crate::runtime::{Execution, RemoteAdmission, RuntimeShared};
use crate::{CancellationToken, TaskCtx, TaskSubmitError, MAX_REMOTE_ENCODED_BYTES};
use crate::{RemoteExecuteReply, RemoteExecuteRequest, RemoteRejection};
use bytes::Bytes;
use kxed_core::catch_handler_panic;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tracing::Instrument;

/// ask future 被 drop（源端取消或 session 退休）时取消远端 handler 观测到的
/// token：远端 handler 因此可以在 `ctx.cancellation()` 上协作退出，而不是被
/// 无声丢弃或跑到底。
struct CancelOnDrop(CancellationToken);

impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        self.0.cancel();
    }
}

impl TaskService {
    /// `KIND_TASK_EXECUTE` 的接收端：先按 wire identity fail-closed 解析 runner，
    /// 再走本机 Task admission（ready + result + running 三项预算），
    /// 最后按源端给出的 identity 重建 `TaskCtx` 执行。
    pub async fn accept_remote_execution(&self, wire: Bytes) -> Result<Bytes, TaskSubmitError> {
        self.accept_remote_execution_checked(wire, |_, _| true)
            .await
    }

    /// 同上，另由宿主按 (identity, version) 判定发送端的 payload 形状与本机一致；不一致时
    /// 以 `SchemaMismatch` 拒绝，coordinator 视为从未执行，不会用旧形状错解 payload。
    pub async fn accept_remote_execution_checked(
        &self,
        wire: Bytes,
        shape_matches: impl FnOnce(&str, u32) -> bool,
    ) -> Result<Bytes, TaskSubmitError> {
        let (request, lease) = crate::durable::remote::decode(&wire)?;
        let reply = if shape_matches(&request.identity, request.version) {
            match self.execute_remote_request(request, lease).await {
                Ok(reply) => reply,
                Err(rejection) => RemoteExecuteReply::Rejected(rejection),
            }
        } else {
            RemoteExecuteReply::Rejected(RemoteRejection::SchemaMismatch)
        };
        // handler 已经执行过时结果编不下也必须回一个结构化 reply：回 handler
        // error 会让 coordinator 判成「从未尝试」并在同一 attempt 内本机重跑。
        crate::codec::encode_bounded(&reply, MAX_REMOTE_ENCODED_BYTES)
            .or_else(|_| {
                crate::codec::encode_bounded(
                    &RemoteExecuteReply::ResultTooLarge,
                    MAX_REMOTE_ENCODED_BYTES,
                )
            })
            .map_err(|_| TaskSubmitError::Serialization)
    }

    async fn execute_remote_request(
        &self,
        request: RemoteExecuteRequest,
        lease: Option<crate::storage::TaskLease>,
    ) -> Result<RemoteExecuteReply, RemoteRejection> {
        let runner = self.inner.registry.normal_runner_for(
            request.kind,
            &request.identity,
            request.version,
            request.payload.len(),
            request.result_limit as usize,
        )?;
        let shared = self.inner.runtime.clone();
        let lease = match lease {
            Some(token) => {
                let durable = self
                    .inner
                    .durable
                    .get()
                    .ok_or(RemoteRejection::SchemaMismatch)?;
                Some(RemoteLease::new(
                    durable.store.clone(),
                    token,
                    request.clone(),
                    shared.clone(),
                ))
            }
            None => None,
        };
        let result_limit = request.result_limit as usize;
        let admission =
            shared.admit_remote_execution(request.payload.len(), result_limit, runner.queue())?;
        let token = CancellationToken::new();
        let context = remote_context(&request, token.clone(), shared.app.clone());
        let guard = CancelOnDrop(token);
        let budget = remote_budget(&request, shared.settings.remote_execute_deadline);
        let span = crate::runtime::RunTrace::remote(request.trace).run_span();
        let execution = run_isolated(
            &shared,
            RemoteExecution {
                runner,
                payload: request.payload,
                context,
                result_limit,
                admission,
                budget,
                lease,
                span,
            },
        )?;
        let reply = execution.await;
        drop(guard);
        Ok(reply)
    }
}

struct RemoteExecution {
    runner: Arc<dyn ErasedRunner>,
    payload: Bytes,
    context: TaskCtx,
    result_limit: usize,
    admission: RemoteAdmission,
    budget: Duration,
    lease: Option<RemoteLease>,
    span: tracing::Span,
}

/// 远端兜底时限取 coordinator 给出的 context deadline 与 attempt 期限中较早的一个，两者都没有才用
/// `remote_execute_deadline`。缺了兜底，coordinator 失联后 handler 会 detach 并长期占住三份额度。
fn remote_budget(request: &RemoteExecuteRequest, default: Duration) -> Duration {
    let Some(deadline) = [
        request.context_deadline_unix_millis,
        request.attempt_deadline_unix_millis,
    ]
    .into_iter()
    .flatten()
    .min()
    .and_then(system_time_from_millis) else {
        return default;
    };
    deadline
        .duration_since(SystemTime::now())
        .unwrap_or_default()
}

/// handler 在独立 task 里跑，配额随它一起移动：ask future 被 drop 之后
/// handler 仍然可以观测取消并自己收尾，期间占用的额度不会提前归还。
/// 任务由 runtime 统一关闭并等待释放，shutdown 不依赖 handler 自愿退出。
fn run_isolated(
    shared: &Arc<RuntimeShared>,
    execution: RemoteExecution,
) -> Result<impl std::future::Future<Output = RemoteExecuteReply>, RemoteRejection> {
    let RemoteExecution {
        runner,
        payload,
        context,
        result_limit,
        admission,
        budget,
        lease,
        span,
    } = execution;
    let deadline = tokio::time::Instant::now().checked_add(budget);
    let identity = runner.identity();
    let task_id = context.id();
    let handle = shared.remote_tasks.spawn(async move {
        let _admission = admission;
        let work = catch_handler_panic(
            "task",
            runner.execute_normal(payload, context, result_limit),
        );
        let work = async {
            match &lease {
                Some(lease) => lease.guard(work).await,
                None => Guarded::Completed(work.await),
            }
        };
        crate::runtime::run_before_deadline(deadline, work)
            .instrument(span)
            .await
    })?;
    Ok(async move {
        match handle.await {
            Ok(Ok(Guarded::Completed(Ok(execution)))) => reply_for(execution),
            // 协调者只收到 Panic 分类并由它计数；源码位置只在执行进程里，这里记下。
            Ok(Ok(Guarded::Completed(Err(panic)))) => {
                tracing::error!(
                    stage = "normal",
                    task_id = %task_id,
                    identity,
                    location = panic.location.as_deref(),
                    "remote Task handler panicked"
                );
                RemoteExecuteReply::Panic
            }
            // handler 从未运行：与停机打断同样交还记录，不计这次 attempt。
            Ok(Ok(Guarded::NotStarted)) => RemoteExecuteReply::Interrupted,
            Ok(Err(_)) | Ok(Ok(Guarded::Stopped)) => RemoteExecuteReply::Aborted,
            Err(error) if error.is_panic() => RemoteExecuteReply::Panic,
            // handler task 只在停机或调度器退出时被 abort。
            Err(_) => RemoteExecuteReply::Interrupted,
        }
    })
}

fn reply_for(execution: Execution) -> RemoteExecuteReply {
    match execution {
        Execution::Success(value) => RemoteExecuteReply::Success(value),
        Execution::Business(value) => RemoteExecuteReply::Business(value),
        Execution::Reduce(value) => RemoteExecuteReply::Reduce(value),
        Execution::ResultTooLarge => RemoteExecuteReply::ResultTooLarge,
        Execution::Codec => RemoteExecuteReply::Codec,
    }
}

/// 远端不新建 identity：`TaskId`、attempt、origin、deadline、幂等 key 与审计操作者全部
/// 来自 coordinator，`ctx` 的这六项在 N=1 与 N>1 下因此完全一致；不带操作者的旧帧按 `system`。
fn remote_context(
    request: &RemoteExecuteRequest,
    token: CancellationToken,
    app: kxed_core::AppCtx,
) -> TaskCtx {
    TaskCtx {
        id: request.task_id,
        attempt: request.attempt,
        mode: crate::TaskMode::Normal,
        origin: request.origin.clone(),
        deadline: request
            .context_deadline_unix_millis
            .and_then(system_time_from_millis),
        cancellation: Arc::new(Cancellation::new(Some(token))),
        idempotency_key: request.idempotency_key.clone(),
        app,
        actor: request
            .actor
            .clone()
            .unwrap_or_else(kxed_core::audit::Actor::system),
    }
}

fn system_time_from_millis(millis: u64) -> Option<SystemTime> {
    UNIX_EPOCH.checked_add(Duration::from_millis(millis))
}

impl RuntimeShared {
    /// 远端执行走与本机提交同一组预算：ready bytes、result bytes、running 并发槽与所属队列的名额。
    /// 拿不到额度在跑 handler 之前立即拒绝，不等待：等待会占住 session 的 ask 并发位，
    /// 拖住同一 session 上的其他 kind；普通选路据 `Busy` 回落本机，亲和选路交给 `RetryPolicy`。
    fn admit_remote_execution(
        &self,
        payload_bytes: usize,
        result_limit: usize,
        queue: Option<&str>,
    ) -> Result<RemoteAdmission, RemoteRejection> {
        // drain 开始后拒收新的入站执行：持续的亲和负载会让 inflight 永远归不了零。已接纳的执行照常跑完；
        // Closed 证明 handler 没跑，coordinator 据此回落本机或按剔除本机的亲和判据改投。
        if !self.is_activated() {
            return Err(RemoteRejection::Closed);
        }
        if self.draining.load(std::sync::atomic::Ordering::Acquire)
            || self.stopping.load(std::sync::atomic::Ordering::Acquire)
            || self.done.load(std::sync::atomic::Ordering::Acquire)
        {
            return Err(RemoteRejection::Closed);
        }
        if !self.ready_pool.accepts(payload_bytes) || !self.result_pool.accepts(result_limit) {
            return Err(RemoteRejection::Busy);
        }
        let payload = self
            .ready_pool
            .try_acquire_raw(payload_bytes)
            .map_err(|_| RemoteRejection::Closed)?
            .ok_or(RemoteRejection::Busy)?;
        let result = self
            .result_pool
            .try_acquire_raw(result_limit)
            .map_err(|_| RemoteRejection::Closed)?
            .ok_or(RemoteRejection::Busy)?;
        let running =
            self.remote_running
                .clone()
                .try_acquire_owned()
                .map_err(|error| match error {
                    tokio::sync::TryAcquireError::Closed => RemoteRejection::Closed,
                    tokio::sync::TryAcquireError::NoPermits => RemoteRejection::Busy,
                })?;
        let queue = self
            .queue_slots
            .try_acquire(queue)
            .ok_or(RemoteRejection::Busy)?;
        Ok(RemoteAdmission {
            _payload: payload,
            _result: result,
            _running: running,
            _queue: queue,
            _inflight: crate::runtime::InflightGuard::new(self.inflight.clone(), self.idle.clone()),
        })
    }
}
