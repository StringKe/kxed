use super::admission::remote::{remote_budget, system_time_from_millis};
use super::TaskService;
use crate::task::context::{AttemptControl, Cancellation, Forwarding};
use crate::task::durable::remote::{Guarded, RemoteLease};
use crate::task::registry::ErasedRunner;
use crate::task::runtime::{Execution, RemoteAdmission, RuntimeShared};
use crate::task::{
    CancellationToken, TaskCtx, TaskOwnerTag, TaskSubmitError, MAX_REMOTE_ENCODED_BYTES,
};
use crate::task::{RemoteExecuteReply, RemoteExecuteRequest, RemoteRejection};
use bytes::Bytes;
use kxed_core::catch_handler_panic;
use std::sync::Arc;
use std::time::Duration;
use tracing::Instrument;

/// 请求 future 被丢弃时触发取消令牌，驱动远端处理器经 `ctx.cancellation()` 协作退出。
struct CancelOnDrop(CancellationToken);

impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        self.0.cancel();
    }
}

impl TaskService {
    /// 执行无协调者来源标识的远端请求；此类调用下的检查点与推迟操作返回 `Unsupported`。
    pub async fn accept_remote_execution(&self, wire: Bytes) -> Result<Bytes, TaskSubmitError> {
        self.accept_execution(wire, None).await
    }

    /// 处理 `KIND_TASK_EXECUTE` 入站请求：校验本机准入预算并按源端上下文执行处理器，检查点经 `coordinator` 回传。
    pub async fn accept_remote_execution_from(
        &self,
        coordinator: TaskOwnerTag,
        wire: Bytes,
    ) -> Result<Bytes, TaskSubmitError> {
        self.accept_execution(wire, Some(coordinator)).await
    }

    async fn accept_execution(
        &self,
        wire: Bytes,
        coordinator: Option<TaskOwnerTag>,
    ) -> Result<Bytes, TaskSubmitError> {
        let (request, lease) = crate::task::durable::remote::decode(&wire)?;
        let reply = match self
            .execute_remote_request(request, lease, coordinator)
            .await
        {
            Ok(reply) => reply,
            Err(rejection) => RemoteExecuteReply::Rejected(rejection),
        };
        // 处理器已执行后若结果超出线路上限，回传结构化 `ResultTooLarge`，避免协调者误判为未执行而重复运行。
        crate::task::codec::encode_bounded(&reply, MAX_REMOTE_ENCODED_BYTES)
            .or_else(|_| {
                crate::task::codec::encode_bounded(
                    &RemoteExecuteReply::ResultTooLarge,
                    MAX_REMOTE_ENCODED_BYTES,
                )
            })
            .map_err(|_| TaskSubmitError::Serialization)
    }

    async fn execute_remote_request(
        &self,
        request: RemoteExecuteRequest,
        lease: Option<crate::task::storage::TaskLease>,
        coordinator: Option<TaskOwnerTag>,
    ) -> Result<RemoteExecuteReply, RemoteRejection> {
        let runner = self.inner.registry.normal_runner_for(
            request.kind,
            &request.name,
            request.version,
            request.payload.len(),
            request.result_limit as usize,
        )?;
        let shared = self.inner.runtime.clone();
        let control = coordinator.map(|coordinator| {
            let forwarding = Forwarding {
                adapter: self.inner.control.clone(),
                coordinator,
                timeout: shared.settings.control_timeout(),
                durable: lease.is_some(),
            };
            let limit = runner.max_input_bytes();
            let progress = request.progress.clone();
            AttemptControl::forwarded(
                request.attempt,
                limit,
                forwarding,
                runner.sealer(),
                progress,
            )
        });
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
                    control.clone(),
                ))
            }
            None => None,
        };
        let result_limit = request.result_limit as usize;
        let admission =
            shared.admit_remote_execution(request.payload.len(), result_limit, runner.queue())?;
        let request_scope = request.request_id.as_ref().map(|id| {
            kxed_core::RequestContext::for_background(id.clone(), shared.app.app_state())
        });
        let scoped_app = match &request_scope {
            Some(req) => kxed_core::AppCtx::with_request(req.clone()),
            None => shared.app.clone(),
        };
        let token = CancellationToken::new();
        let context = remote_context(
            &request,
            token.clone(),
            shared.current_drain_token(),
            scoped_app,
            control.clone(),
        );
        let guard = CancelOnDrop(token);
        let budget = remote_budget(&request, shared.settings.remote_execute_timeout);
        let span = crate::task::runtime::RunTrace::remote(request.trace, request.request_id)
            .run_span(&request.name, request.task_id, request.attempt);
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
                control,
                request_scope,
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
    control: Option<Arc<AttemptControl>>,
    request_scope: Option<kxed_core::RequestContext>,
}

/// 在独立受管任务中运行处理器并绑定准入配额，确保调用侧丢弃请求后配额仍保持至处理器实际退出。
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
        control,
        request_scope,
    } = execution;
    let deadline = tokio::time::Instant::now().checked_add(budget);
    let name = runner.name();
    let task_id = context.id();
    let handle = shared.remote_tasks.spawn(async move {
        let _admission = admission;
        let execute = async move {
            let fut = runner.execute_normal(payload, context, result_limit);
            match request_scope {
                Some(req) => kxed_core::audit::within_request(req, fut).await,
                None => fut.await,
            }
        };
        let work = catch_handler_panic(("task", name), execute);
        let work = async {
            match &lease {
                Some(lease) => lease.guard(work).await,
                None => Guarded::Completed(work.await),
            }
        };
        crate::task::runtime::run_before_deadline(deadline, work)
            .instrument(span)
            .await
    })?;
    Ok(async move {
        match handle.await {
            Ok(Ok(Guarded::Completed(Ok(execution)))) => {
                reply_for(execution, control.and_then(|control| control.snoozed()))
            }
            Ok(Ok(Guarded::Completed(Err(panic)))) => {
                tracing::error!(
                    phase = "normal",
                    task_id = %task_id,
                    name,
                    location = panic.location.as_deref(),
                    "remote Task handler panicked"
                );
                RemoteExecuteReply::Panic
            }
            Ok(Ok(Guarded::NotStarted)) => RemoteExecuteReply::Interrupted,
            Ok(Err(_)) | Ok(Ok(Guarded::Stopped)) => RemoteExecuteReply::Aborted,
            Err(error) if error.is_panic() => RemoteExecuteReply::Panic,
            Err(_) => RemoteExecuteReply::Interrupted,
        }
    })
}

/// 仅当处理器返回 `Ok` 时兑现 `snooze_for` 推迟请求；返回 `Err` 时按业务错误应答。
fn reply_for(execution: Execution, snoozed: Option<Duration>) -> RemoteExecuteReply {
    match execution {
        Execution::Success(value) => match snoozed {
            Some(delay) => RemoteExecuteReply::Snoozed(delay),
            None => RemoteExecuteReply::Success(value),
        },
        Execution::Business(value) => RemoteExecuteReply::Business(value),
        Execution::Reduce(value) => RemoteExecuteReply::Reduce(value),
        Execution::ResultTooLarge => RemoteExecuteReply::ResultTooLarge,
        Execution::Codec => RemoteExecuteReply::Codec,
        Execution::InputUnreadable => RemoteExecuteReply::InputUnreadable,
    }
}

/// 按协调者传入的标识、重试次数、来源、截止时刻、幂等键与操作者重建 `TaskCtx`，使单机与跨进程上下文保持一致。
fn remote_context(
    request: &RemoteExecuteRequest,
    token: CancellationToken,
    drain: CancellationToken,
    app: kxed_core::AppCtx,
    attempt_control: Option<Arc<AttemptControl>>,
) -> TaskCtx {
    let deadline = request
        .context_deadline_unix_ms
        .and_then(system_time_from_millis);
    TaskCtx {
        id: request.task_id,
        attempt: request.attempt,
        mode: crate::task::TaskMode::Normal,
        origin: request.origin.clone(),
        deadline,
        cancellation: Arc::new(Cancellation::new(Some(token))),
        drain,
        idempotency_key: request.idempotency_key.clone(),
        app: crate::task::context::deadline::app_until(&app, deadline),
        actor: request
            .actor
            .clone()
            .unwrap_or_else(kxed_core::audit::Actor::system),
        attempt_control,
        heartbeat_suppressed: Arc::new(std::sync::atomic::AtomicBool::new(false)),
    }
}
