use super::TaskService;
use crate::adapter::{RemoteExecuteReply, RemoteExecuteRequest, RemoteRejection};
use crate::context::Cancellation;
use crate::registry::ErasedRunner;
use crate::runtime::{Execution, RemoteAdmission, RuntimeShared};
use crate::{CancellationToken, TaskContext, TaskSubmitError, MAX_REMOTE_ENCODED_BYTES};
use bytes::Bytes;
use futures_util::FutureExt;
use std::panic::AssertUnwindSafe;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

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
    /// 最后按源端给出的 identity 重建 `TaskContext` 执行。
    pub async fn accept_remote_execution(&self, wire: Bytes) -> Result<Bytes, TaskSubmitError> {
        let request: RemoteExecuteRequest =
            crate::codec::decode_bounded(&wire).map_err(|_| TaskSubmitError::Serialization)?;
        let reply = match self.execute_remote_request(request).await {
            Ok(reply) => reply,
            Err(rejection) => RemoteExecuteReply::Rejected(rejection),
        };
        crate::codec::encode_bounded(&reply, MAX_REMOTE_ENCODED_BYTES)
            .map_err(|_| TaskSubmitError::Serialization)
    }

    async fn execute_remote_request(
        &self,
        request: RemoteExecuteRequest,
    ) -> Result<RemoteExecuteReply, RemoteRejection> {
        let runner = self.inner.registry.normal_runner_for(
            request.kind,
            &request.identity,
            request.version,
        )?;
        let shared = self.inner.runtime.clone();
        let result_limit = request.result_limit as usize;
        let admission = shared
            .admit_remote_execution(request.payload.len(), result_limit)
            .await?;
        let token = CancellationToken::new();
        let context = remote_context(&request, token.clone());
        let guard = CancelOnDrop(token);
        let execution = run_isolated(runner, request.payload, context, result_limit, admission);
        let reply = execution.await;
        drop(guard);
        Ok(reply)
    }
}

/// handler 在独立 task 里跑，配额随它一起移动：ask future 被 drop 之后
/// handler 仍然可以观测取消并自己收尾，期间占用的额度不会提前归还。
fn run_isolated(
    runner: Arc<dyn ErasedRunner>,
    payload: Bytes,
    context: TaskContext,
    result_limit: usize,
    admission: RemoteAdmission,
) -> impl std::future::Future<Output = RemoteExecuteReply> {
    let handle = tokio::spawn(async move {
        let _admission = admission;
        AssertUnwindSafe(runner.execute_normal(payload, context, result_limit))
            .catch_unwind()
            .await
    });
    async move {
        match handle.await {
            Ok(Ok(execution)) => reply_for(execution),
            Ok(Err(_)) => RemoteExecuteReply::Panic,
            Err(error) if error.is_panic() => RemoteExecuteReply::Panic,
            Err(_) => RemoteExecuteReply::Rejected(RemoteRejection::Closed),
        }
    }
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

/// 远端不新建 identity：`TaskId`、attempt、origin、deadline 与幂等 key 全部
/// 来自 coordinator，`ctx` 的这五项在 N=1 与 N>1 下因此完全一致。
fn remote_context(request: &RemoteExecuteRequest, token: CancellationToken) -> TaskContext {
    TaskContext::new(
        request.task_id,
        request.attempt,
        crate::TaskMode::Normal,
        request.origin.clone(),
        request
            .context_deadline_unix_millis
            .and_then(system_time_from_millis),
        Arc::new(Cancellation::new(Some(token))),
        request.idempotency_key.clone(),
    )
}

fn system_time_from_millis(millis: u64) -> Option<SystemTime> {
    UNIX_EPOCH.checked_add(Duration::from_millis(millis))
}

impl RuntimeShared {
    /// 远端执行走与本机提交同一组预算：ready bytes、result bytes 与
    /// running 并发槽；拿不到额度就在跑 handler 之前拒绝，
    /// 让 coordinator 回落本机而不是在这里无界堆积。
    async fn admit_remote_execution(
        &self,
        payload_bytes: usize,
        result_limit: usize,
    ) -> Result<RemoteAdmission, RemoteRejection> {
        if self.stopping.load(std::sync::atomic::Ordering::Acquire)
            || self.done.load(std::sync::atomic::Ordering::Acquire)
        {
            return Err(RemoteRejection::Closed);
        }
        if !self.ready_pool.accepts(payload_bytes) || !self.result_pool.accepts(result_limit) {
            return Err(RemoteRejection::Busy);
        }
        let deadline = tokio::time::Instant::now() + self.settings.admission_deadline;
        let payload = tokio::time::timeout_at(deadline, self.ready_pool.acquire_raw(payload_bytes))
            .await
            .map_err(|_| RemoteRejection::Busy)?
            .map_err(|_| RemoteRejection::Closed)?;
        let result = tokio::time::timeout_at(deadline, self.result_pool.acquire_raw(result_limit))
            .await
            .map_err(|_| RemoteRejection::Busy)?
            .map_err(|_| RemoteRejection::Closed)?;
        let running =
            tokio::time::timeout_at(deadline, self.remote_running.clone().acquire_owned())
                .await
                .map_err(|_| RemoteRejection::Busy)?
                .map_err(|_| RemoteRejection::Closed)?;
        Ok(RemoteAdmission {
            _payload: payload,
            _result: result,
            _running: running,
        })
    }
}
