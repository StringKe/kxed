use crate::task::entry::StoredOutcome;
use crate::task::graph::{ChildWork, GraphRoot, MapperExecution, MapperJob, ReducerJob};
use crate::task::metrics::PanicStage;
use crate::task::runtime::{run_before_deadline, Execution, RuntimeShared};
use crate::task::{TaskFuture, TaskMode, TaskStatus};
use kxed_core::{catch_handler_panic, CaughtPanic};
use std::sync::Arc;
use tokio::time::Instant;

mod child;
use child::finish_child;
pub(in crate::task::runtime) use child::run_child;

pub(in crate::task::runtime) enum GraphWorkerDone {
    Mapper(Arc<GraphRoot>, StageResult<MapperExecution>),
    /// 最后一项是这次 child attempt 运行的时长，供慢阈值判定。
    Child(
        Arc<GraphRoot>,
        Box<ChildWork>,
        StageResult<Execution>,
        std::time::Duration,
    ),
    Reducer(Arc<GraphRoot>, StageResult<Execution>),
}

pub(in crate::task::runtime) enum StageResult<T> {
    Value(T),
    Cancelled,
    Deadline,
    AttemptTimeout,
    Panic(CaughtPanic),
    /// 只有 child 会走远端：本机无 execution 资格且远端没接手时的终局。
    NoExecutor,
    /// 只有 child 会走远端：handler 确定没有运行。
    NotExecuted,
    /// 只有 child 会走远端：请求已交出但结果未知。
    Indeterminate,
}

pub(in crate::task::runtime) fn run_mapper(job: MapperJob) -> TaskFuture<'static, GraphWorkerDone> {
    Box::pin(async move {
        let root = job.root;
        let context = root.task_context(root.mode, 0);
        let future = job.runner.execute_mapper(
            job.payload,
            context,
            crate::task::registry::GraphScope::Memory(root.clone()),
            root.result_limit,
        );
        let result = run_stage(&root, future, None).await;
        GraphWorkerDone::Mapper(root, result)
    })
}

pub(in crate::task::runtime) fn run_reducer(
    job: ReducerJob,
) -> TaskFuture<'static, GraphWorkerDone> {
    Box::pin(async move {
        let root = job.root;
        let context = root.task_context(TaskMode::MapReduce, 0);
        let future = job.reducer.execute(
            context,
            crate::task::registry::GraphScope::Memory(root.clone()),
            root.result_limit,
        );
        let result = run_stage(&root, future, None).await;
        GraphWorkerDone::Reducer(root, result)
    })
}

async fn run_stage<T>(
    root: &Arc<GraphRoot>,
    future: TaskFuture<'static, T>,
    attempt_timeout: Option<std::time::Duration>,
) -> StageResult<T> {
    let boundary = catch_handler_panic(("task", root.entry.name), future);
    let attempt = attempt_timeout.and_then(|timeout| Instant::now().checked_add(timeout));
    let timer = match (root.deadline, attempt) {
        (Some(root), Some(attempt)) if root <= attempt => Some((root, false)),
        (Some(_), Some(attempt)) => Some((attempt, true)),
        (Some(root), None) => Some((root, false)),
        (None, Some(attempt)) => Some((attempt, true)),
        (None, None) => None,
    };
    tokio::select! {
        biased;
        _ = root.entry.cancellation.cancelled() => StageResult::Cancelled,
        result = async {
            match timer {
                Some((deadline, attempt)) => match run_before_deadline(Some(deadline), boundary).await {
                    Err(_) if attempt => StageResult::AttemptTimeout,
                    Err(_) => StageResult::Deadline,
                    Ok(Ok(value)) => StageResult::Value(value),
                    Ok(Err(panic)) => StageResult::Panic(panic),
                },
                None => match boundary.await {
                    Ok(value) => StageResult::Value(value),
                    Err(panic) => StageResult::Panic(panic),
                },
            }
        } => result,
    }
}

pub(in crate::task::runtime) fn finish_graph_worker(shared: &RuntimeShared, done: GraphWorkerDone) {
    match done {
        GraphWorkerDone::Mapper(root, result) => finish_mapper(shared, root, result),
        GraphWorkerDone::Child(root, work, result, elapsed) => {
            finish_child(shared, root, work, result, elapsed)
        }
        GraphWorkerDone::Reducer(root, result) => finish_reducer(shared, root, result),
    }
}

fn finish_mapper(
    shared: &RuntimeShared,
    root: Arc<GraphRoot>,
    result: StageResult<MapperExecution>,
) {
    if let StageResult::Panic(panic) = &result {
        shared.metrics.record_panic(
            PanicStage::Map,
            root.mode,
            root.entry.id,
            root.entry.kind,
            root.entry.name,
            panic,
        );
    }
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
        StageResult::AttemptTimeout
        | StageResult::Panic(_)
        | StageResult::NotExecuted
        | StageResult::Indeterminate => {
            shared.finish_graph(root, TaskStatus::Failed, StoredOutcome::FailedPanic)
        }
        StageResult::NoExecutor => {
            shared.finish_graph(root, TaskStatus::Failed, StoredOutcome::FailedNoExecutor)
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
    }
    shared.settle_graphs(Instant::now());
}

fn finish_reducer(shared: &RuntimeShared, root: Arc<GraphRoot>, result: StageResult<Execution>) {
    if let StageResult::Panic(panic) = &result {
        shared.metrics.record_panic(
            PanicStage::Reduce,
            root.mode,
            root.entry.id,
            root.entry.kind,
            root.entry.name,
            panic,
        );
    }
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
        StageResult::AttemptTimeout
        | StageResult::Panic(_)
        | StageResult::NotExecuted
        | StageResult::Indeterminate => {
            shared.finish_graph(root, TaskStatus::Failed, StoredOutcome::FailedPanic)
        }
        StageResult::NoExecutor => {
            shared.finish_graph(root, TaskStatus::Failed, StoredOutcome::FailedNoExecutor)
        }
    }
}
