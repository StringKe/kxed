use super::dispatch::{Dispatch, Dispatched};
use crate::entry::{Entry, StoredOutcome, WorkItem};
use crate::metrics::{AttemptOutcome, PanicStage};
use crate::registry::ErasedRunner;
use crate::runtime::{run_before_deadline, Execution, RuntimeShared};
use crate::{TaskCtx, TaskFuture, TaskMode, TaskRouteAdapter, TaskStatus};
use kxed_core::{catch_handler_panic, CaughtPanic, FailureClass};
use std::sync::Arc;
use std::time::Duration;
use tokio::time::Instant;
use tracing::Instrument;

mod retry;
pub(in crate::runtime) mod slow;
use retry::{finish_attempt_timeout, finish_business, finish_retryable};

pub(in crate::runtime) struct WorkerDone {
    entry: Arc<Entry>,
    work: WorkItem,
    result: WorkerResult,
    /// 这次 attempt 运行了多久；没有进入执行（取消、交还）时为 `None`。
    ran: Option<Duration>,
}

enum WorkerResult {
    Execution(Execution),
    Cancelled,
    Panic(CaughtPanic),
    AbsoluteDeadline,
    /// 只来自本机 attempt 期限到期。
    AttemptTimeout,
    NotExecuted,
    Indeterminate,
    NoExecutor,
    /// 持久任务交还存储；`started` 决定交还失败时按结果未知还是确定未执行收尾。
    Handoff {
        started: bool,
    },
}

pub(in crate::runtime) fn run_worker(
    entry: Arc<Entry>,
    mut work: WorkItem,
    adapter: Arc<dyn TaskRouteAdapter>,
    metrics: Arc<crate::metrics::TaskMetrics>,
    default_remote_deadline: Duration,
    handoff_delay: Duration,
    app: kxed_core::AppCtx,
) -> TaskFuture<'static, WorkerDone> {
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
        let queue = entry.queue.unwrap_or(crate::DEFAULT_TASK_QUEUE);
        metrics.record_queue_wait(queue, entry.name, waited);
        let context = TaskCtx {
            id: entry.id,
            attempt: work.attempt,
            mode: TaskMode::Normal,
            origin: work.origin.clone(),
            deadline: work.context_deadline,
            cancellation: entry.cancellation.clone(),
            idempotency_key: work.idempotency_key.clone(),
            app: crate::context::deadline::app_until(&app, work.context_deadline),
            actor: work.actor.clone(),
        };
        let runner = work.runner.clone();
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
        let invocation = async move {
            match super::dispatch::run(Dispatch {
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
            })
            .await
            {
                Dispatched::Execution(execution) => WorkerResult::Execution(execution),
                Dispatched::Panic => WorkerResult::Panic(CaughtPanic::default()),
                Dispatched::Unreachable if durable => WorkerResult::Handoff { started: false },
                Dispatched::Interrupted if durable => WorkerResult::Handoff { started: true },
                Dispatched::Unreachable | Dispatched::Rejected => WorkerResult::NotExecuted,
                Dispatched::Interrupted | Dispatched::Indeterminate => WorkerResult::Indeterminate,
                Dispatched::NoExecutor => WorkerResult::NoExecutor,
            }
        }
        .instrument(span);
        let boundary = catch_handler_panic("task", invocation);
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
            // 已观察到取消时，不得随机选择同样就绪的业务 future 继续副作用。
            biased;
            _ = entry.cancellation.cancelled() => WorkerResult::Cancelled,
            result = execution => result,
        };
        let elapsed = now.elapsed();
        if let WorkerResult::Handoff { started } = result {
            // 同一 attempt 写回未开始并推迟一小段：释放后立刻重领只会再撞同一个停机中的目标。
            result = WorkerResult::Cancelled;
            if let Some(lease) = &work.durable {
                if !lease.hand_off(work.attempt, handoff_delay).await {
                    result = if started {
                        WorkerResult::Indeterminate
                    } else {
                        WorkerResult::NotExecuted
                    };
                }
            }
        }
        let outcome = attempt_outcome(&result);
        if let Some(outcome) = outcome {
            observer.record_attempt(outcome);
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
                        // 退避长于存储重试间隔时交还记录，等待期间不占 lane 0 的领取名额；到期由任一进程按检查点领取。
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

/// 一次 attempt 失败的分类，`RetryPolicy` 只看它决定是否重试；`None` 表示这个结局不进入重试判定。
fn attempt_class(result: &WorkerResult, runner: &dyn ErasedRunner) -> Option<FailureClass> {
    match result {
        WorkerResult::Execution(Execution::Business(error)) => Some(runner.business_class(error)),
        WorkerResult::Execution(Execution::InputUnreadable) | WorkerResult::NotExecuted => {
            Some(FailureClass::NotExecuted)
        }
        WorkerResult::Panic(_) | WorkerResult::AttemptTimeout | WorkerResult::Indeterminate => {
            Some(FailureClass::Indeterminate)
        }
        _ => None,
    }
}

fn effective_timeout(
    absolute: Option<Instant>,
    attempt: Option<Instant>,
) -> Option<(Instant, WorkerResult)> {
    match (absolute, attempt) {
        (Some(absolute), Some(attempt)) if absolute <= attempt => {
            Some((absolute, WorkerResult::AbsoluteDeadline))
        }
        (Some(_), Some(attempt)) => Some((attempt, WorkerResult::AttemptTimeout)),
        (Some(absolute), None) => Some((absolute, WorkerResult::AbsoluteDeadline)),
        (None, Some(attempt)) => Some((attempt, WorkerResult::AttemptTimeout)),
        (None, None) => None,
    }
}

pub(in crate::runtime) fn finish_worker(shared: &RuntimeShared, done: WorkerDone) {
    shared.stop_running(done.entry.id);
    if let Some(elapsed) = done.ran {
        let ran = slow::RanAttempt {
            task: done.entry.name,
            task_id: done.entry.id,
            attempt: done.work.attempt,
            elapsed,
        };
        let declared = done.work.runner.slow_threshold();
        slow::observe(shared.settings.slow_threshold, declared, &ran);
    }
    if done.entry.cancellation.is_cancelled() {
        shared.finish(done.entry, TaskStatus::Cancelled, StoredOutcome::Cancelled);
        return;
    }
    let attempt = done.work.attempt;
    match done.result {
        WorkerResult::Cancelled | WorkerResult::Handoff { .. } => {
            shared.finish(done.entry, TaskStatus::Cancelled, StoredOutcome::Cancelled);
        }
        WorkerResult::AbsoluteDeadline => finish_deadline(shared, done.entry),
        WorkerResult::AttemptTimeout => finish_attempt_timeout(shared, done.entry, done.work),
        WorkerResult::NotExecuted => finish_retryable(
            shared,
            done.entry,
            done.work,
            FailureClass::NotExecuted,
            StoredOutcome::FailedNotExecuted { attempt },
        ),
        WorkerResult::Indeterminate => finish_retryable(
            shared,
            done.entry,
            done.work,
            FailureClass::Indeterminate,
            StoredOutcome::FailedIndeterminate { attempt },
        ),
        WorkerResult::Panic(_) => finish_retryable(
            shared,
            done.entry,
            done.work,
            FailureClass::Indeterminate,
            StoredOutcome::FailedPanic,
        ),
        // 输入解不开时 handler 没运行，可以换进程再试；次数用尽仍解不开才按编码失败结算。
        WorkerResult::Execution(Execution::InputUnreadable) => finish_retryable(
            shared,
            done.entry,
            done.work,
            FailureClass::NotExecuted,
            StoredOutcome::FailedCodec,
        ),
        WorkerResult::Execution(Execution::Codec) => {
            finish_failed(shared, done.entry, StoredOutcome::FailedCodec);
        }
        WorkerResult::Execution(Execution::ResultTooLarge) => finish_failed(
            shared,
            done.entry,
            StoredOutcome::FailedResultTooLarge {
                limit: done.work.result_limit,
            },
        ),
        WorkerResult::Execution(Execution::Success(value)) => {
            shared.finish(
                done.entry,
                TaskStatus::Succeeded,
                StoredOutcome::Succeeded(value),
            );
        }
        WorkerResult::Execution(Execution::Business(error)) => {
            finish_business(shared, done.entry, done.work, error);
        }
        WorkerResult::Execution(Execution::Reduce(_)) => {
            finish_failed(shared, done.entry, StoredOutcome::FailedCodec);
        }
        // 配置性失败：本机没有 execution 资格，重试落到同一个进程还是跑不了。
        WorkerResult::NoExecutor => {
            finish_failed(shared, done.entry, StoredOutcome::FailedNoExecutor);
        }
    }
}

fn attempt_outcome(result: &WorkerResult) -> Option<AttemptOutcome> {
    Some(match result {
        WorkerResult::Execution(Execution::Success(_)) => AttemptOutcome::Success,
        WorkerResult::Execution(Execution::Business(_)) => AttemptOutcome::Business,
        WorkerResult::Execution(
            Execution::Codec | Execution::InputUnreadable | Execution::Reduce(_),
        ) => AttemptOutcome::Codec,
        WorkerResult::Execution(Execution::ResultTooLarge) => AttemptOutcome::Codec,
        WorkerResult::Panic(_) => AttemptOutcome::Panic,
        WorkerResult::AttemptTimeout | WorkerResult::AbsoluteDeadline => AttemptOutcome::Timeout,
        WorkerResult::NotExecuted => AttemptOutcome::NotExecuted,
        WorkerResult::Indeterminate => AttemptOutcome::Indeterminate,
        WorkerResult::NoExecutor => AttemptOutcome::Lost,
        WorkerResult::Cancelled | WorkerResult::Handoff { .. } => return None,
    })
}

fn finish_failed(shared: &RuntimeShared, entry: Arc<Entry>, outcome: StoredOutcome) {
    shared.finish(entry, TaskStatus::Failed, outcome);
}

#[cfg(test)]
mod slow_tests;
#[cfg(test)]
mod tests;

fn finish_deadline(shared: &RuntimeShared, entry: Arc<Entry>) {
    shared.finish(
        entry,
        TaskStatus::DeadlineExceeded,
        StoredOutcome::DeadlineExceeded,
    );
}
