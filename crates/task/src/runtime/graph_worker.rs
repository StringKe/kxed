use super::RuntimeShared;
use crate::entry::StoredOutcome;
use crate::graph::{
    store_child_result, ChildResultInput, ChildWork, GraphRoot, MapperExecution, MapperJob,
    ReducerJob,
};
use crate::{RetryableFailure, TaskContext, TaskFuture, TaskMode, TaskRouteAdapter, TaskStatus};
use futures_util::FutureExt;
use std::panic::AssertUnwindSafe;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use tokio::time::Instant;

pub(super) enum GraphWorkerDone {
    Mapper(Arc<GraphRoot>, StageResult<MapperExecution>),
    Child(
        Arc<GraphRoot>,
        Box<ChildWork>,
        StageResult<super::Execution>,
    ),
    Reducer(Arc<GraphRoot>, StageResult<super::Execution>),
}

pub(super) enum StageResult<T> {
    Value(T),
    Cancelled,
    Deadline,
    AttemptTimeout,
    Panic,
    Lost,
}

pub(super) fn run_mapper(job: MapperJob) -> TaskFuture<'static, GraphWorkerDone> {
    Box::pin(async move {
        let root = job.root;
        let context = root.task_context(root.mode, 0);
        let future =
            job.runner
                .execute_mapper(job.payload, context, root.clone(), root.result_limit);
        let result = run_stage(&root, future, None).await;
        GraphWorkerDone::Mapper(root, result)
    })
}

pub(super) fn run_reducer(job: ReducerJob) -> TaskFuture<'static, GraphWorkerDone> {
    Box::pin(async move {
        let root = job.root;
        let context = root.task_context(TaskMode::MapReduce, 0);
        let future = job
            .reducer
            .execute(context, root.clone(), root.result_limit);
        let result = run_stage(&root, future, None).await;
        GraphWorkerDone::Reducer(root, result)
    })
}

pub(super) fn run_child(
    root: Arc<GraphRoot>,
    work: ChildWork,
    adapter: Arc<dyn TaskRouteAdapter>,
) -> TaskFuture<'static, GraphWorkerDone> {
    Box::pin(async move {
        let context = TaskContext::new(
            work.id.context_id(),
            work.attempt,
            TaskMode::Normal,
            root.origin.clone(),
            root.context_deadline,
            root.entry.cancellation.clone(),
            root.idempotency_key.clone(),
        );
        let kind = work.kind;
        let runner = work.runner.clone();
        let payload = work.payload.clone();
        let result_limit = work.result_limit;
        let future = Box::pin(async move {
            super::dispatch::run(adapter, kind, runner, payload, context, result_limit).await
        });
        let result = match run_stage(&root, future, root.retry.attempt_timeout()).await {
            StageResult::Value(Ok(execution)) => StageResult::Value(execution),
            StageResult::Value(Err(())) | StageResult::Lost => StageResult::Lost,
            StageResult::Cancelled => StageResult::Cancelled,
            StageResult::Deadline => StageResult::Deadline,
            StageResult::AttemptTimeout => StageResult::AttemptTimeout,
            StageResult::Panic => StageResult::Panic,
        };
        GraphWorkerDone::Child(root, Box::new(work), result)
    })
}

async fn run_stage<T>(
    root: &Arc<GraphRoot>,
    future: TaskFuture<'static, T>,
    attempt_timeout: Option<std::time::Duration>,
) -> StageResult<T> {
    let boundary = AssertUnwindSafe(future).catch_unwind();
    let attempt = attempt_timeout.and_then(|timeout| Instant::now().checked_add(timeout));
    let timer = match (root.deadline, attempt) {
        (Some(root), Some(attempt)) if root <= attempt => Some((root, false)),
        (Some(_), Some(attempt)) => Some((attempt, true)),
        (Some(root), None) => Some((root, false)),
        (None, Some(attempt)) => Some((attempt, true)),
        (None, None) => None,
    };
    tokio::select! {
        _ = root.entry.cancellation.cancelled() => StageResult::Cancelled,
        result = async {
            match timer {
                Some((deadline, attempt)) => match tokio::time::timeout_at(deadline, boundary).await {
                    Err(_) if attempt => StageResult::AttemptTimeout,
                    Err(_) => StageResult::Deadline,
                    Ok(Ok(value)) => StageResult::Value(value),
                    Ok(Err(_)) => StageResult::Panic,
                },
                None => match boundary.await {
                    Ok(value) => StageResult::Value(value),
                    Err(_) => StageResult::Panic,
                },
            }
        } => result,
    }
}

pub(super) fn finish_graph_worker(shared: &RuntimeShared, done: GraphWorkerDone) {
    match done {
        GraphWorkerDone::Mapper(root, result) => finish_mapper(shared, root, result),
        GraphWorkerDone::Child(root, work, result) => finish_child(shared, root, work, result),
        GraphWorkerDone::Reducer(root, result) => finish_reducer(shared, root, result),
    }
}

fn finish_mapper(
    shared: &RuntimeShared,
    root: Arc<GraphRoot>,
    result: StageResult<MapperExecution>,
) {
    if root.is_closed() {
        return;
    }
    match result {
        StageResult::Cancelled => {
            shared.finish_graph(root, TaskStatus::Cancelled, StoredOutcome::Cancelled)
        }
        StageResult::Deadline => shared.finish_graph(
            root,
            TaskStatus::DeadlineExceeded,
            StoredOutcome::DeadlineExceeded,
        ),
        StageResult::AttemptTimeout | StageResult::Panic => {
            shared.finish_graph(root, TaskStatus::Failed, StoredOutcome::FailedPanic)
        }
        StageResult::Value(MapperExecution::MapError(error)) => {
            shared.finish_graph(root, TaskStatus::Failed, StoredOutcome::FailedMap(error))
        }
        StageResult::Value(MapperExecution::ResultTooLarge) => {
            let limit = root.result_limit;
            shared.finish_graph(
                root,
                TaskStatus::Failed,
                StoredOutcome::FailedResultTooLarge { limit },
            )
        }
        StageResult::Value(MapperExecution::Codec) => {
            shared.finish_graph(root, TaskStatus::Failed, StoredOutcome::FailedCodec)
        }
        StageResult::Value(MapperExecution::Mapped) if root.is_sealed() => root.mapper_done(None),
        StageResult::Value(MapperExecution::Reducer(reducer)) if root.is_sealed() => {
            root.mapper_done(Some(reducer))
        }
        StageResult::Value(MapperExecution::Mapped | MapperExecution::Reducer(_)) => {
            shared.finish_graph(root, TaskStatus::Failed, StoredOutcome::FailedMapNotSealed)
        }
        StageResult::Lost => shared.finish_graph(root, TaskStatus::Lost, StoredOutcome::Lost),
    }
    shared.settle_graphs(Instant::now());
}

fn finish_reducer(
    shared: &RuntimeShared,
    root: Arc<GraphRoot>,
    result: StageResult<super::Execution>,
) {
    if root.is_closed() {
        return;
    }
    match result {
        StageResult::Value(execution) => shared.finish_graph_execution(root, execution),
        StageResult::Cancelled => {
            shared.finish_graph(root, TaskStatus::Cancelled, StoredOutcome::Cancelled)
        }
        StageResult::Deadline => shared.finish_graph(
            root,
            TaskStatus::DeadlineExceeded,
            StoredOutcome::DeadlineExceeded,
        ),
        StageResult::AttemptTimeout | StageResult::Panic => {
            shared.finish_graph(root, TaskStatus::Failed, StoredOutcome::FailedPanic)
        }
        StageResult::Lost => shared.finish_graph(root, TaskStatus::Lost, StoredOutcome::Lost),
    }
}

fn finish_child(
    shared: &RuntimeShared,
    root: Arc<GraphRoot>,
    work: Box<ChildWork>,
    result: StageResult<super::Execution>,
) {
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
    if let Some(failure) = retryable(&result) {
        match retry_child(shared, &root, work, failure) {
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
    result: StageResult<super::Execution>,
) {
    let work = *work;
    let (status, outcome) = terminal_child(&work, result);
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
    root.finish_child(id, attempt, status, stored);
    shared.settle_graphs(Instant::now());
}

fn retryable(result: &StageResult<super::Execution>) -> Option<RetryableFailure> {
    match result {
        StageResult::AttemptTimeout => Some(RetryableFailure::AttemptTimeout),
        StageResult::Panic => Some(RetryableFailure::Panic),
        StageResult::Value(super::Execution::Codec) => Some(RetryableFailure::Codec),
        StageResult::Value(super::Execution::Business(_)) => Some(RetryableFailure::Business),
        _ => None,
    }
}

fn retry_child(
    shared: &RuntimeShared,
    root: &Arc<GraphRoot>,
    mut work: Box<ChildWork>,
    failure: RetryableFailure,
) -> Result<(), Box<ChildWork>> {
    if shared.draining.load(Ordering::Acquire)
        || !root.retry.retries(failure)
        || work.attempt.saturating_add(1) >= root.retry.max_attempts()
    {
        return Err(work);
    }
    let due = Instant::now() + root.retry.backoff();
    if root.deadline.is_some_and(|deadline| due >= deadline) {
        return Err(work);
    }
    work.attempt += 1;
    root.retry_child(due, *work);
    Ok(())
}

fn terminal_child(
    work: &ChildWork,
    result: StageResult<super::Execution>,
) -> (TaskStatus, StoredOutcome) {
    match result {
        StageResult::Value(super::Execution::Success(bytes)) => {
            (TaskStatus::Succeeded, StoredOutcome::Succeeded(bytes))
        }
        StageResult::Value(super::Execution::Business(bytes)) if work.attempt > 0 => (
            TaskStatus::Failed,
            StoredOutcome::RetryExhausted {
                attempts: work.attempt + 1,
                last: bytes,
            },
        ),
        StageResult::Value(super::Execution::Business(bytes)) => {
            (TaskStatus::Failed, StoredOutcome::FailedBusiness(bytes))
        }
        StageResult::AttemptTimeout => (
            TaskStatus::Failed,
            StoredOutcome::FailedAttemptTimeout {
                attempt: work.attempt,
            },
        ),
        StageResult::Panic => (TaskStatus::Failed, StoredOutcome::FailedPanic),
        StageResult::Value(super::Execution::ResultTooLarge) => (
            TaskStatus::Failed,
            StoredOutcome::FailedResultTooLarge {
                limit: work.result_limit,
            },
        ),
        StageResult::Value(super::Execution::Codec | super::Execution::Reduce(_)) => {
            (TaskStatus::Failed, StoredOutcome::FailedCodec)
        }
        StageResult::Cancelled => (TaskStatus::Cancelled, StoredOutcome::Cancelled),
        StageResult::Deadline => (
            TaskStatus::DeadlineExceeded,
            StoredOutcome::DeadlineExceeded,
        ),
        StageResult::Lost => (TaskStatus::Lost, StoredOutcome::Lost),
    }
}
