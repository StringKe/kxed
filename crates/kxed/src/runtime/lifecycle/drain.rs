use super::super::types::{Runtime, RuntimeTask, ShutdownTaskSet, TrackedChildTask};
use futures_util::stream::FuturesUnordered;
use futures_util::StreamExt;
use std::future::Future;
use std::time::Instant;
use tokio::task::JoinHandle;

pub(super) async fn drain_runtime_tasks(
    runtime: &Runtime,
    tasks: Vec<RuntimeTask>,
    owner: &ShutdownTaskSet<'_>,
    deadline: Option<Instant>,
) -> bool {
    let aborts = tasks
        .iter()
        .map(RuntimeTask::abort_handle)
        .collect::<Vec<_>>();
    let mut pending = tasks
        .into_iter()
        .map(RuntimeTask::join)
        .collect::<FuturesUnordered<_>>();
    let Some(deadline) = deadline else {
        record_runtime_results(runtime, &mut pending).await;
        return false;
    };
    let timeout = tokio::time::sleep_until(deadline.into());
    tokio::pin!(timeout);
    loop {
        tokio::select! {
            biased;
            _ = &mut timeout => {
                for task in &aborts {
                    task.abort();
                }
                owner.abort_pending();
                record_runtime_results(runtime, &mut pending).await;
                return true;
            }
            result = pending.next() => match result {
                Some(error) => record_runtime_result(runtime, error),
                None => return false,
            }
        }
    }
}

/// UDP handler 不带取消信号，等到全局 deadline 会让随后的 Task barrier 与 Resident `deactivate` 预算归零；
/// 切片到期后 abort receive 任务，未完成的 handler future 随之 drop。
pub(super) async fn drain_udp_receivers(
    runtime: &Runtime,
    tasks: Vec<RuntimeTask>,
    window: Instant,
) -> bool {
    let aborts = tasks
        .iter()
        .map(RuntimeTask::abort_handle)
        .collect::<Vec<_>>();
    let mut pending = tasks
        .into_iter()
        .map(RuntimeTask::join)
        .collect::<FuturesUnordered<_>>();
    let settled =
        tokio::time::timeout_at(window.into(), record_runtime_results(runtime, &mut pending))
            .await
            .is_ok();
    if settled {
        return false;
    }
    let unfinished = aborts.iter().filter(|task| !task.is_finished()).count();
    for _ in 0..unfinished {
        runtime
            .shutdown_metrics
            .cancelled(super::super::metrics::shutdown::ShutdownSurface::Udp);
    }
    let cancelled = unfinished > 0;
    for task in &aborts {
        task.abort();
    }
    record_runtime_results(runtime, &mut pending).await;
    cancelled
}

async fn record_runtime_results(
    runtime: &Runtime,
    pending: &mut FuturesUnordered<impl Future<Output = Option<String>>>,
) {
    while let Some(error) = pending.next().await {
        record_runtime_result(runtime, error);
    }
}

fn record_runtime_result(runtime: &Runtime, error: Option<String>) {
    if let Some(error) = error {
        runtime.task_failed(error);
    }
}

pub(super) async fn drain_child_tasks(
    runtime: &Runtime,
    tasks: Vec<TrackedChildTask>,
    owner: &ShutdownTaskSet<'_>,
    deadline: Option<Instant>,
) -> bool {
    let aborts = tasks
        .iter()
        .filter_map(|task| task.task.as_ref().map(JoinHandle::abort_handle))
        .collect::<Vec<_>>();
    let mut pending = tasks
        .into_iter()
        .map(TrackedChildTask::join)
        .collect::<FuturesUnordered<_>>();
    let Some(deadline) = deadline else {
        record_child_results(runtime, &mut pending).await;
        return false;
    };
    let timeout = tokio::time::sleep_until(deadline.into());
    tokio::pin!(timeout);
    loop {
        tokio::select! {
            biased;
            _ = &mut timeout => {
                for task in &aborts {
                    task.abort();
                }
                owner.abort_pending();
                record_child_results(runtime, &mut pending).await;
                return true;
            }
            result = pending.next() => match result {
                Some(result) => record_child_result(runtime, result),
                None => return false,
            }
        }
    }
}

async fn record_child_results(
    runtime: &Runtime,
    pending: &mut FuturesUnordered<
        impl Future<Output = std::result::Result<(), tokio::task::JoinError>>,
    >,
) {
    while let Some(result) = pending.next().await {
        record_child_result(runtime, result);
    }
}

fn record_child_result(runtime: &Runtime, result: std::result::Result<(), tokio::task::JoinError>) {
    match result {
        Ok(()) => {}
        Err(error) if error.is_cancelled() => {}
        Err(error) => runtime.task_failed(format!("child task: {error}")),
    }
}
