use super::SchedulerDone;
use crate::task::entry::{Entry, StoredOutcome, WorkItem};
use crate::task::graph::{ChildWork, GraphRoot};
use crate::task::runtime::execution::ExecutionPermit;
use crate::task::runtime::execution::graph::{run_child, run_mapper, run_reducer};
use crate::task::runtime::execution::worker::{WorkerHost, run_worker};
use crate::task::runtime::{QueueSlot, RuntimeShared};
use crate::task::{TaskFuture, TaskMode, TaskStatus};
use std::future::Future;
use std::sync::Arc;
use tokio::time::Instant;

pub(super) enum Launch {
    Worker(TaskFuture<'static, SchedulerDone>),
    Settled,
    Idle,
}

/// 已接纳的 child 先于新 root：先发 root 会让新 mapper 与等容量的 mapper 一起占住执行位，child 拿不到位置。
/// 连续发出 `concurrency` 个 child 后让 ready 先走一次，持续的图负载不会饿死普通任务。
pub(super) fn launch(
    shared: &Arc<RuntimeShared>,
    execution: ExecutionPermit,
    now: Instant,
    child_streak: &mut usize,
) -> Launch {
    if let Some(job) = shared.pop_reducer() {
        return worker(execution, async move {
            SchedulerDone::Graph(run_reducer(job).await)
        });
    }
    if *child_streak < shared.settings.concurrency {
        if let Some((root, work)) = shared.pop_graph_child(now) {
            *child_streak += 1;
            return launch_child(shared, execution, root, work);
        }
    }
    if let Some((entry, work, slot)) = shared.pop_ready() {
        *child_streak = 0;
        return launch_ready(shared, execution, now, entry, work, slot);
    }
    if let Some((root, work)) = shared.pop_graph_child(now) {
        return launch_child(shared, execution, root, work);
    }
    execution.discard();
    Launch::Idle
}

fn launch_ready(
    shared: &Arc<RuntimeShared>,
    execution: ExecutionPermit,
    now: Instant,
    entry: Arc<Entry>,
    work: WorkItem,
    slot: QueueSlot,
) -> Launch {
    if work.deadline.is_some_and(|deadline| now >= deadline) {
        shared.finish(
            entry,
            TaskStatus::DeadlineExceeded,
            StoredOutcome::DeadlineExceeded,
        );
        execution.discard();
        return Launch::Settled;
    }
    shared.start_running(entry.clone());
    if work.runner.mode() != TaskMode::Normal {
        let job = shared.start_graph(entry, work);
        let root = job.root.clone();
        root.hold_execution(execution.into_raw());
        return Launch::Worker(Box::pin(async move {
            let done = run_mapper(job).await;
            root.release_execution();
            SchedulerDone::Graph(done)
        }));
    }
    let host = WorkerHost {
        adapter: shared.adapter.clone(),
        metrics: shared.metrics.clone(),
        middleware: shared.middleware.get().cloned().unwrap_or_default(),
        default_remote_deadline: shared.settings.remote_execute_timeout,
        handoff_delay: shared.settings.storage_retry_backoff(),
        app: shared.app.clone(),
        forwarded: shared.forwarded.clone(),
        drain_token: shared.current_drain_token(),
    };
    // 队列名额先于执行槽交还：执行槽析构时唤醒调度器，此时被名额挡住的项已能出队。
    worker(execution, async move {
        let _slot = slot;
        SchedulerDone::Normal(Box::new(run_worker(entry, work, host).await))
    })
}

fn launch_child(
    shared: &Arc<RuntimeShared>,
    execution: ExecutionPermit,
    root: Arc<GraphRoot>,
    work: ChildWork,
) -> Launch {
    let adapter = shared.adapter.clone();
    let metrics = shared.metrics.clone();
    let default_remote_deadline = shared.settings.remote_execute_timeout;
    worker(execution, async move {
        SchedulerDone::Graph(run_child(root, work, adapter, metrics, default_remote_deadline).await)
    })
}

fn worker(
    execution: ExecutionPermit,
    run: impl Future<Output = SchedulerDone> + Send + 'static,
) -> Launch {
    Launch::Worker(Box::pin(async move {
        let _execution = execution;
        run.await
    }))
}
