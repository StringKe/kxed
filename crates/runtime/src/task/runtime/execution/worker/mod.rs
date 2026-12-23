use super::dispatch::Dispatch;
use crate::task::entry::{Entry, WorkItem};
use crate::task::metrics::PanicStage;
use crate::task::runtime::{run_before_deadline, Execution};
use crate::task::{TaskCtx, TaskFuture, TaskMode, TaskRouteAdapter};
use kxed_core::{catch_handler_panic, CaughtPanic, FailureClass};
use outcome::{attempt_class, attempt_control, attempt_outcome, effective_timeout};
use std::sync::Arc;
use std::time::Duration;
use tokio::time::Instant;
use tracing::Instrument;

mod finish;
mod outcome;
mod retry;
pub(in crate::task::runtime) mod slow;
#[cfg(test)]
mod slow_tests;
#[cfg(test)]
mod tests;

pub(in crate::task::runtime) use finish::finish_worker;
use finish::{finish_deadline, finish_failed};

pub(in crate::task::runtime) struct WorkerDone {
    entry: Arc<Entry>,
    work: WorkItem,
    result: WorkerResult,
    /// 本次尝试实际运行时长；取消或交还未进入执行时为 `None`。
    ran: Option<Duration>,
}

enum WorkerResult {
    Execution(Execution),
    Cancelled,
    Panic(CaughtPanic),
    AbsoluteDeadline,
    /// 本机单次尝试时限到期。
    AttemptTimeout,
    NotExecuted,
    Indeterminate,
    NoExecutor,
    /// 持久任务交还存储；`started` 决定交还失败时按结果未知或确定未执行收尾，`immediate` 表示协作交还写回 `Queued`。
    Handoff {
        started: bool,
        immediate: bool,
    },
    /// 中间件返回 `Err`；`ran` 标识内层处理器是否已运行完毕。
    Refused {
        class: FailureClass,
        ran: bool,
    },
    /// 显式内存模式下处理器调用 `snooze_for` 后返回 `Ok`。
    Snoozed(Duration),
}

impl WorkerResult {
    fn succeeded(&self) -> bool {
        matches!(self, Self::Execution(Execution::Success(_)))
    }
}

pub(in crate::task::runtime) struct WorkerHost {
    pub adapter: Arc<dyn TaskRouteAdapter>,
    pub metrics: Arc<crate::task::metrics::TaskMetrics>,
    pub middleware: crate::task::middleware::Chain,
    pub default_remote_deadline: Duration,
    pub handoff_delay: Duration,
    pub app: kxed_core::AppCtx,
    pub forwarded: Arc<crate::task::runtime::ForwardedAttempts>,
    pub drain_token: crate::task::CancellationToken,
}

pub(in crate::task::runtime) fn run_worker(
    entry: Arc<Entry>,
    mut work: WorkItem,
    host: WorkerHost,
) -> TaskFuture<'static, WorkerDone> {
    let WorkerHost {
        adapter,
        metrics,
        middleware,
        default_remote_deadline,
        handoff_delay,
        app,
        forwarded,
        drain_token,
    } = host;
    Box::pin(async move {
        if let Some(lease) = &work.durable {
            if !lease.begin(work.attempt).await {
                return WorkerDone {
                    entry,
                    work,
                    result: WorkerResult::Cancelled,
                    ran: None,
                };
            }
        }
        let waited = work.trace.queue_wait();
        let waited = waited.unwrap_or_else(|| entry.admitted_at.elapsed());
        let queue = entry.queue.unwrap_or(crate::task::DEFAULT_TASK_QUEUE);
        metrics.record_queue_wait(queue, entry.name, waited);
        let request_scope = work
            .trace
            .request_id()
            .map(|id| kxed_core::RequestContext::for_background(id.to_owned(), app.app_state()));
        let scoped_app = match &request_scope {
            Some(request) => kxed_core::AppCtx::with_request(request.clone()),
            None => app.clone(),
        };
        let control = attempt_control(&work);
        entry.reset_heartbeat_suppression();
        let context = TaskCtx {
            id: entry.id,
            attempt: work.attempt,
            mode: TaskMode::Normal,
            origin: work.origin.clone(),
            deadline: work.context_deadline,
            cancellation: entry.cancellation.clone(),
            drain: drain_token,
            idempotency_key: work.idempotency_key.clone(),
            app: crate::task::context::deadline::app_until(&scoped_app, work.context_deadline),
            actor: work.actor.clone(),
            attempt_control: Some(control.clone()),
            heartbeat_suppressed: entry.heartbeat_suppressed_flag(),
        };
        let runner = work.runner.clone();
        let middleware = crate::task::middleware::for_runner(&middleware, runner.as_ref());
        let payload = work.payload.clone();
        let affinity = work.affinity.clone();
        let result_limit = work.result_limit;
        let kind = entry.kind;
        let lease = work.durable.as_ref().map(|lease| lease.token);
        let now = Instant::now();
        let attempt_timeout = work.retry.attempt_timeout();
        let remote_deadline = super::dispatch::remote_deadline(
            now,
            work.deadline,
            attempt_timeout,
            default_remote_deadline,
        );
        let observer = metrics.clone();
        let durable = lease.is_some();
        let span = work.trace.run_span(entry.name, entry.id, work.attempt);
        let (task_id, attempt) = (entry.id, work.attempt);
        let invocation = async move {
            let run = async move {
                let wrapped = context.clone();
                let dispatch = super::dispatch::run(Dispatch {
                    adapter,
                    kind,
                    runner,
                    payload,
                    affinity,
                    context,
                    result_limit,
                    remote_deadline,
                    attempt_timeout,
                    metrics,
                    lease,
                    forwarded: Some(forwarded),
                });
                let verdict =
                    crate::task::middleware::wrap(&middleware, &wrapped, Box::pin(dispatch)).await;
                outcome::dispatched(verdict, durable, task_id, attempt)
            };
            match request_scope {
                Some(request) => kxed_core::audit::within_request(request, run).await,
                None => run.await,
            }
        }
        .instrument(span);
        let boundary = catch_handler_panic(("task", entry.name), invocation);
        let attempt = attempt_timeout.and_then(|timeout| now.checked_add(timeout));
        let timeout = effective_timeout(work.deadline, attempt);
        let execution = async move {
            match timeout {
                None => boundary.await.unwrap_or_else(WorkerResult::Panic),
                Some((deadline, kind)) => {
                    match run_before_deadline(Some(deadline), boundary).await {
                        Err(_) => kind,
                        Ok(Err(panic)) => WorkerResult::Panic(panic),
                        Ok(Ok(result)) => result,
                    }
                }
            }
        };
        let execution = async {
            match &work.durable {
                Some(lease) => lease
                    .guard(execution)
                    .await
                    .unwrap_or(WorkerResult::Cancelled),
                None => execution.await,
            }
        };
        let mut result = tokio::select! {
            biased;
            _ = entry.cancellation.cancelled() => WorkerResult::Cancelled,
            result = execution => result,
        };
        let elapsed = now.elapsed();
        if work.durable.is_none() {
            work.progress = control.saved();
        }
        if control.is_handoff_requested()
            && !entry.cancellation.is_cancelled()
            && !result.succeeded()
        {
            result = WorkerResult::Handoff {
                started: true,
                immediate: true,
            };
        }
        if let WorkerResult::Handoff { started, immediate } = result {
            // 保持当前 attempt 编号写回；协作交还立即置回 `Queued`，故障交还延后一小段触发时刻。
            result = WorkerResult::Cancelled;
            if let Some(lease) = &work.durable {
                let handed_off = if immediate {
                    lease.hand_off_immediately(work.attempt).await
                } else {
                    lease.hand_off(work.attempt, handoff_delay).await
                };
                if !handed_off {
                    result = if started {
                        WorkerResult::Indeterminate
                    } else {
                        WorkerResult::NotExecuted
                    };
                }
            }
        }
        if let Some(delay) = control.snoozed().filter(|_| result.succeeded()) {
            result = outcome::snoozed(&work, delay).await;
        }
        let outcome = attempt_outcome(&result);
        if let Some(outcome) = outcome {
            observer.record_attempt(outcome);
        }
        if kxed_core::debug_trace::is_recording() {
            crate::business_trace::record_task_attempt(
                entry.name,
                work.attempt,
                elapsed,
                result.succeeded(),
            );
        }
        let ran = outcome.map(|_| elapsed);
        if let WorkerResult::Panic(panic) = &result {
            observer.record_panic(
                PanicStage::Normal,
                entry.mode,
                entry.id,
                entry.kind,
                entry.name,
                panic,
            );
        }
        if let Some(lease) = &work.durable {
            if let Some(class) = attempt_class(&result, work.runner.as_ref()) {
                if work.retry.retries_after(class, work.attempt) {
                    let delay = work.retry.delay(entry.id, work.attempt + 1);
                    let due = Instant::now() + delay;
                    if work.deadline.is_none_or(|deadline| due < deadline) {
                        work.retry_due = lease.retry(work.attempt + 1, delay).await;
                        // 退避时长超过交还阈值时释放本机领取槽位，到期后由任意节点按检查点重新领取。
                        if work.retry_due.is_none() || delay > handoff_delay {
                            result = WorkerResult::Cancelled;
                        }
                    }
                }
            }
        }
        WorkerDone {
            entry,
            work,
            result,
            ran,
        }
    })
}
