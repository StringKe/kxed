use super::dispatch::{Dispatch, Dispatched};
use crate::entry::{Entry, StoredOutcome, WorkItem};
use crate::metrics::{AttemptOutcome, PanicStage};
use crate::runtime::{run_before_deadline, Execution, RuntimeShared};
use crate::{RetryableFailure, TaskContext, TaskFuture, TaskMode, TaskRouteAdapter, TaskStatus};
use kxed_core::{catch_handler_panic, CaughtPanic};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;
use tokio::time::Instant;

pub(in crate::runtime) struct WorkerDone {
    entry: Arc<Entry>,
    work: WorkItem,
    result: WorkerResult,
}

enum WorkerResult {
    Execution(Execution),
    Cancelled,
    Panic(CaughtPanic),
    AbsoluteDeadline,
    AttemptTimeout,
    NoExecutor,
    Handoff,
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
                };
            }
        }
        let context = TaskContext {
            id: entry.id,
            attempt: work.attempt,
            mode: TaskMode::Normal,
            origin: work.origin.clone(),
            deadline: work.context_deadline,
            cancellation: entry.cancellation.clone(),
            idempotency_key: work.idempotency_key.clone(),
            app,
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
                metrics,
                lease,
            })
            .await
            {
                Dispatched::Execution(execution) => WorkerResult::Execution(execution),
                Dispatched::Panic => WorkerResult::Panic(CaughtPanic::default()),
                Dispatched::Unreachable if durable => WorkerResult::Handoff,
                Dispatched::Indeterminate | Dispatched::Unreachable => WorkerResult::AttemptTimeout,
                Dispatched::NoExecutor => WorkerResult::NoExecutor,
            }
        };
        let boundary = catch_handler_panic(invocation);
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
        if matches!(result, WorkerResult::Handoff) {
            // 同一 attempt 写回未开始并推迟一小段：释放后立刻重领只会再撞同一个停机中的目标。
            result = WorkerResult::Cancelled;
            if let Some(lease) = &work.durable {
                if !lease.hand_off(work.attempt, handoff_delay).await {
                    result = WorkerResult::AttemptTimeout;
                }
            }
        }
        if let Some(outcome) = attempt_outcome(&result) {
            observer.record_attempt(outcome);
        }
        if let WorkerResult::Panic(panic) = &result {
            observer.record_panic(
                PanicStage::Normal,
                entry.mode,
                entry.id,
                entry.kind,
                entry.identity,
                panic,
            );
        }
        if let Some(lease) = &work.durable {
            if let Some(failure) = retryable(&result) {
                if work.retry.retries(failure) && work.attempt + 1 < work.retry.max_attempts() {
                    let delay = work.retry.delay(entry.id, work.attempt + 1);
                    let due = Instant::now() + delay;
                    if work.deadline.is_none_or(|deadline| due < deadline) {
                        work.retry_due = lease.retry(work.attempt + 1, delay).await;
                        if work.retry_due.is_none() {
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
        }
    })
}

fn retryable(result: &WorkerResult) -> Option<RetryableFailure> {
    match result {
        WorkerResult::Execution(Execution::Business(_)) => Some(RetryableFailure::Business),
        WorkerResult::Execution(Execution::Codec) => Some(RetryableFailure::Codec),
        WorkerResult::Panic(_) => Some(RetryableFailure::Panic),
        WorkerResult::AttemptTimeout => Some(RetryableFailure::AttemptTimeout),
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
    if done.entry.cancellation.is_cancelled() {
        shared.finish(done.entry, TaskStatus::Cancelled, StoredOutcome::Cancelled);
        return;
    }
    match done.result {
        WorkerResult::Cancelled | WorkerResult::Handoff => {
            shared.finish(done.entry, TaskStatus::Cancelled, StoredOutcome::Cancelled);
        }
        WorkerResult::AbsoluteDeadline => finish_deadline(shared, done.entry),
        WorkerResult::AttemptTimeout => finish_attempt_timeout(shared, done.entry, done.work),
        WorkerResult::Panic(_) => finish_retryable(
            shared,
            done.entry,
            done.work,
            RetryableFailure::Panic,
            StoredOutcome::FailedPanic,
        ),
        WorkerResult::Execution(Execution::Codec) => finish_retryable(
            shared,
            done.entry,
            done.work,
            RetryableFailure::Codec,
            StoredOutcome::FailedCodec,
        ),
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
        WorkerResult::Execution(Execution::Codec | Execution::Reduce(_)) => AttemptOutcome::Codec,
        WorkerResult::Execution(Execution::ResultTooLarge) => AttemptOutcome::Codec,
        WorkerResult::Panic(_) => AttemptOutcome::Panic,
        WorkerResult::AttemptTimeout | WorkerResult::AbsoluteDeadline => AttemptOutcome::Timeout,
        WorkerResult::NoExecutor => AttemptOutcome::Lost,
        WorkerResult::Cancelled | WorkerResult::Handoff => return None,
    })
}

fn finish_retryable(
    shared: &RuntimeShared,
    entry: Arc<Entry>,
    work: WorkItem,
    failure: RetryableFailure,
    outcome: StoredOutcome,
) {
    if retry(shared, entry.clone(), work, failure).is_none() {
        finish_failed(shared, entry, outcome);
    }
}

fn finish_business(shared: &RuntimeShared, entry: Arc<Entry>, work: WorkItem, error: bytes::Bytes) {
    let attempt = work.attempt;
    if retry(shared, entry.clone(), work, RetryableFailure::Business).is_some() {
        return;
    }
    let attempts = attempt.saturating_add(1);
    let outcome = if attempts > 1 {
        StoredOutcome::RetryExhausted {
            attempts,
            last: error,
        }
    } else {
        StoredOutcome::FailedBusiness(error)
    };
    finish_failed(shared, entry, outcome);
}

fn finish_attempt_timeout(shared: &RuntimeShared, entry: Arc<Entry>, work: WorkItem) {
    let attempt = work.attempt;
    if retry(
        shared,
        entry.clone(),
        work,
        RetryableFailure::AttemptTimeout,
    )
    .is_none()
    {
        finish_failed(
            shared,
            entry,
            StoredOutcome::FailedAttemptTimeout { attempt },
        );
    }
}

fn retry(
    shared: &RuntimeShared,
    entry: Arc<Entry>,
    mut work: WorkItem,
    failure: RetryableFailure,
) -> Option<()> {
    // drain 期间 internal gate 继续接纳 retry：只有 stopping 才真的停手，
    // 否则滚动重启窗口内带 retry 的 Task 会被整批判成不可重试。
    if shared.stopping.load(Ordering::Acquire)
        || !work.retry.retries(failure)
        || work.attempt.saturating_add(1) >= work.retry.max_attempts()
    {
        return None;
    }
    let due = work
        .retry_due
        .take()
        .unwrap_or_else(|| Instant::now() + work.retry.delay(entry.id, work.attempt + 1));
    if work.deadline.is_some_and(|deadline| due >= deadline) {
        finish_deadline(shared, entry);
        return Some(());
    }
    work.attempt += 1;
    if entry.put_retry(work) {
        shared.push_retry(due, entry);
    }
    Some(())
}

fn finish_failed(shared: &RuntimeShared, entry: Arc<Entry>, outcome: StoredOutcome) {
    shared.finish(entry, TaskStatus::Failed, outcome);
}

fn finish_deadline(shared: &RuntimeShared, entry: Arc<Entry>) {
    shared.finish(
        entry,
        TaskStatus::DeadlineExceeded,
        StoredOutcome::DeadlineExceeded,
    );
}
