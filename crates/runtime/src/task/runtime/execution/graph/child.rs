use super::{GraphWorkerDone, StageResult, run_stage};
use crate::task::entry::StoredOutcome;
use crate::task::graph::{
    ChildFailureClass, ChildResultInput, ChildWork, GraphRoot, store_child_result,
};
use crate::task::metrics::{AttemptOutcome, PanicStage};
use crate::task::runtime::execution::dispatch::{Dispatch, Dispatched};
use crate::task::runtime::execution::worker::slow;
use crate::task::runtime::{Execution, RuntimeShared};
use crate::task::{TaskCtx, TaskFuture, TaskMode, TaskRouteAdapter, TaskStatus};
use kxed_core::{CaughtPanic, FailureClass};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;
use tokio::time::Instant;

pub(in crate::task::runtime) fn run_child(
    root: Arc<GraphRoot>,
    work: ChildWork,
    adapter: Arc<dyn TaskRouteAdapter>,
    metrics: Arc<crate::task::metrics::TaskMetrics>,
    default_remote_deadline: Duration,
) -> TaskFuture<'static, GraphWorkerDone> {
    Box::pin(async move {
        let context = TaskCtx {
            id: work.id.context_id(),
            attempt: work.attempt,
            mode: TaskMode::Normal,
            origin: root.origin.clone(),
            deadline: root.context_deadline,
            cancellation: root.entry.cancellation.clone(),
            drain: root.drain_token.clone(),
            idempotency_key: root.idempotency_key.clone(),
            app: crate::task::context::deadline::app_until(&root.app, root.context_deadline),
            actor: root.actor.clone(),
            attempt_control: None,
            heartbeat_suppressed: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        };
        let kind = work.kind;
        let runner = work.runner.clone();
        let payload = work.payload.clone();
        let affinity = root.affinity.clone();
        let result_limit = work.result_limit;
        let attempt_timeout = root.retry.attempt_timeout();
        let started = Instant::now();
        let remote_deadline = crate::task::runtime::execution::dispatch::remote_deadline(
            started,
            root.deadline,
            attempt_timeout,
            default_remote_deadline,
        );
        let future = Box::pin(async move {
            crate::task::runtime::execution::dispatch::run(Dispatch {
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
                lease: None,
                forwarded: None,
            })
            .await
        });
        let result = match run_stage(&root, future, root.retry.attempt_timeout()).await {
            StageResult::Value(Dispatched::Execution(execution)) => StageResult::Value(execution),
            StageResult::Value(Dispatched::Panic) => StageResult::Panic(CaughtPanic::default()),
            StageResult::Value(Dispatched::Unreachable | Dispatched::Rejected) => {
                StageResult::NotExecuted
            }
            StageResult::Value(Dispatched::Indeterminate | Dispatched::Interrupted) => {
                StageResult::Indeterminate
            }
            StageResult::Value(Dispatched::NoExecutor) => StageResult::NoExecutor,
            StageResult::Cancelled => StageResult::Cancelled,
            StageResult::Deadline => StageResult::Deadline,
            StageResult::AttemptTimeout => StageResult::AttemptTimeout,
            StageResult::Panic(panic) => StageResult::Panic(panic),
            StageResult::NoExecutor => StageResult::NoExecutor,
            StageResult::NotExecuted => StageResult::NotExecuted,
            StageResult::Indeterminate => StageResult::Indeterminate,
        };
        GraphWorkerDone::Child(root, Box::new(work), result, started.elapsed())
    })
}

pub(super) fn finish_child(
    shared: &RuntimeShared,
    root: Arc<GraphRoot>,
    work: Box<ChildWork>,
    result: StageResult<Execution>,
    elapsed: Duration,
) {
    if let Some(outcome) = attempt_outcome(&result) {
        shared.metrics.record_attempt(outcome);
        let ran = slow::RanAttempt {
            task: work.runner.name(),
            task_id: work.id.context_id(),
            attempt: work.attempt,
            elapsed,
        };
        slow::observe(
            shared.settings.slow_threshold,
            work.runner.slow_threshold(),
            &ran,
        );
    }
    if let StageResult::Panic(panic) = &result {
        shared.metrics.record_panic(
            PanicStage::Normal,
            TaskMode::Normal,
            work.id.context_id(),
            work.kind,
            work.runner.name(),
            panic,
        );
    }
    if root.is_closed() {
        return;
    }
    if matches!(result, StageResult::Cancelled) {
        shared.finish_graph(root, TaskStatus::Cancelled, StoredOutcome::Cancelled);
        return;
    }
    if matches!(result, StageResult::Deadline) {
        shared.finish_graph(
            root,
            TaskStatus::DeadlineExceeded,
            StoredOutcome::DeadlineExceeded,
        );
        return;
    }
    if let Some(class) = attempt_class(&result, &work) {
        match retry_child(shared, &root, work, class) {
            Ok(()) => return,
            Err(returned) => return finish_terminal_child(shared, root, returned, result),
        }
    }
    finish_terminal_child(shared, root, work, result);
}

fn finish_terminal_child(
    shared: &RuntimeShared,
    root: Arc<GraphRoot>,
    work: Box<ChildWork>,
    result: StageResult<Execution>,
) {
    let work = *work;
    let exhausted = work.attempt > 0 && work.attempt.saturating_add(1) >= root.retry.max_attempts();
    let (status, outcome) = terminal_child(&work, result, exhausted.then_some(root.retry));
    let failure = failure_class(&outcome);
    let id = work.id;
    let attempt = work.attempt;
    let attempts = attempt.saturating_add(1);
    let (status, stored) = store_child_result(ChildResultInput {
        kind: work.kind,
        version: work.version,
        key: work.key,
        attempts,
        result_lease: work.result_lease,
        graph_lease: work.graph_lease,
        root_lease: work.root_lease,
        status,
        outcome,
    });
    root.finish_child(id, attempt, status, failure, stored);
    shared.settle_graphs(Instant::now());
}

/// handler 返回 `Err(E)` 与重试耗尽归入业务拒绝，其余 failed 终态归入执行或传输故障。
fn failure_class(outcome: &StoredOutcome) -> ChildFailureClass {
    match outcome {
        StoredOutcome::FailedBusiness(_) | StoredOutcome::RetryExhausted { .. } => {
            ChildFailureClass::Business
        }
        _ => ChildFailureClass::Transport,
    }
}

fn attempt_outcome(result: &StageResult<Execution>) -> Option<AttemptOutcome> {
    Some(match result {
        StageResult::Value(Execution::Success(_)) => AttemptOutcome::Success,
        StageResult::Value(Execution::Business(_)) => AttemptOutcome::Business,
        StageResult::Value(
            Execution::Codec
            | Execution::InputUnreadable
            | Execution::Reduce(_)
            | Execution::ResultTooLarge,
        ) => AttemptOutcome::Codec,
        StageResult::Panic(_) => AttemptOutcome::Panic,
        StageResult::AttemptTimeout | StageResult::Deadline => AttemptOutcome::Timeout,
        StageResult::NotExecuted => AttemptOutcome::NotExecuted,
        StageResult::Indeterminate => AttemptOutcome::Indeterminate,
        StageResult::NoExecutor => AttemptOutcome::Lost,
        StageResult::Cancelled => return None,
    })
}

/// 与 Normal root 同一张分类表，child 继承 root 的 `RetryPolicy`。
fn attempt_class(result: &StageResult<Execution>, work: &ChildWork) -> Option<FailureClass> {
    match result {
        StageResult::Value(Execution::Business(error)) => Some(work.runner.business_class(error)),
        StageResult::Value(Execution::InputUnreadable) | StageResult::NotExecuted => {
            Some(FailureClass::NotExecuted)
        }
        StageResult::AttemptTimeout | StageResult::Panic(_) | StageResult::Indeterminate => {
            Some(FailureClass::Indeterminate)
        }
        _ => None,
    }
}

fn retry_child(
    shared: &RuntimeShared,
    root: &Arc<GraphRoot>,
    mut work: Box<ChildWork>,
    class: FailureClass,
) -> Result<(), Box<ChildWork>> {
    // drain 期间继续接纳已入队 graph 的 child retry，仅在 stopping 时停手。
    if shared.stopping.load(Ordering::Acquire) || !root.retry.retries_after(class, work.attempt) {
        return Err(work);
    }
    let due = Instant::now() + root.retry.delay(work.id.context_id(), work.attempt + 1);
    if root.deadline.is_some_and(|deadline| due >= deadline) {
        return Err(work);
    }
    work.attempt += 1;
    root.retry_child(due, *work);
    Ok(())
}

/// `exhausted` 是次数用尽时的策略：业务错误按它可重试才记 `RetryExhausted`，已定的错误保持 `FailedBusiness`。
fn terminal_child(
    work: &ChildWork,
    result: StageResult<Execution>,
    exhausted: Option<crate::task::RetryPolicy>,
) -> (TaskStatus, StoredOutcome) {
    match result {
        StageResult::Value(Execution::Success(bytes)) => {
            (TaskStatus::Succeeded, StoredOutcome::Succeeded(bytes))
        }
        StageResult::Value(Execution::Business(bytes))
            if exhausted.is_some_and(|retry| {
                work.runner
                    .business_class(&bytes)
                    .can_retry(retry.is_idempotent())
            }) =>
        {
            (
                TaskStatus::Failed,
                StoredOutcome::RetryExhausted {
                    attempts: work.attempt + 1,
                    last: bytes,
                },
            )
        }
        StageResult::Value(Execution::Business(bytes)) => {
            (TaskStatus::Failed, StoredOutcome::FailedBusiness(bytes))
        }
        StageResult::AttemptTimeout => (
            TaskStatus::Failed,
            StoredOutcome::FailedAttemptTimeout {
                attempt: work.attempt,
            },
        ),
        StageResult::Panic(_) => (TaskStatus::Failed, StoredOutcome::FailedPanic),
        StageResult::Value(Execution::ResultTooLarge) => (
            TaskStatus::Failed,
            StoredOutcome::FailedResultTooLarge {
                limit: work.result_limit,
            },
        ),
        StageResult::Value(
            Execution::Codec | Execution::InputUnreadable | Execution::Reduce(_),
        ) => (TaskStatus::Failed, StoredOutcome::FailedCodec),
        StageResult::NoExecutor => (TaskStatus::Failed, StoredOutcome::FailedNoExecutor),
        StageResult::NotExecuted => (
            TaskStatus::Failed,
            StoredOutcome::FailedNotExecuted {
                attempt: work.attempt,
            },
        ),
        StageResult::Indeterminate => (
            TaskStatus::Failed,
            StoredOutcome::FailedIndeterminate {
                attempt: work.attempt,
            },
        ),
        StageResult::Cancelled => (TaskStatus::Cancelled, StoredOutcome::Cancelled),
        StageResult::Deadline => (
            TaskStatus::DeadlineExceeded,
            StoredOutcome::DeadlineExceeded,
        ),
    }
}
