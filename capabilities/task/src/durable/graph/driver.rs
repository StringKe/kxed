use super::GraphExecution;
use crate::durable::envelope::system_instant;
use crate::durable::Renewal;
use crate::entry::StoredOutcome;
use crate::metrics::{GraphPhase, StorageOperation};
use crate::storage::TaskStoreError;
use crate::TaskStatus;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use tokio::time::Instant;

struct Owner(Arc<GraphExecution>);

impl Drop for Owner {
    fn drop(&mut self) {
        self.0.cancellation.cancel();
        self.0.lease.revoke();
        self.0
            .memory
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .take();
    }
}

pub(super) async fn run(root: Arc<GraphExecution>) -> Result<(), TaskStoreError> {
    let _owner = Owner(root.clone());
    let settings = &root.shared.settings;
    let started = Instant::now();
    // 执行 future 必须先释放事务，终态提交才能取得同一 root 的锁。
    if let Some((status, outcome)) = execute(&root).await? {
        let _phase = root.shared.metrics.graph_phase(GraphPhase::Settle);
        let (status, wire) = encode(&root, status, outcome);
        while renew_if_due(&root).await {
            let finish = root.lease.store.finish(
                root.lease.token,
                status,
                wire.clone(),
                settings.result_ttl,
            );
            match tokio::time::timeout(settings.control_deadline, finish).await {
                Ok(Ok(won)) => {
                    if won {
                        root.shared
                            .metrics
                            .record_terminal(root.envelope.mode, status);
                        root.shared.metrics.record_duration(started.elapsed());
                    }
                    return Ok(());
                }
                error => storage_error(&root, StorageOperation::Finish, error)?,
            }
            tokio::select! {
                () = root.lease.revoked.cancelled() => break,
                () = tokio::time::sleep(settings.storage_poll_interval) => {},
            }
        }
    }
    let failure = *root
        .failure
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    match failure.or(root.lease.failure()) {
        Some(error) => Err(error),
        None => {
            super::super::job::release(&root.shared, &*root.lease.store, root.lease.token).await;
            Ok(())
        }
    }
}

async fn execute(
    root: &Arc<GraphExecution>,
) -> Result<Option<super::stages::Outcome>, TaskStoreError> {
    let deadline = root.envelope.deadline.map(system_instant).transpose()?;
    let expired = async {
        match deadline {
            Some(deadline) => tokio::time::sleep_until(deadline).await,
            None => std::future::pending().await,
        }
    };
    // 监控等待连接时仍须轮询执行，否则执行持有的事务无法提交并归还连接。
    tokio::select! {
        biased;
        result = watch(root) => result.map(|()| None),
        () = expired => {
            root.cancellation.cancel();
            Ok(Some((TaskStatus::DeadlineExceeded, StoredOutcome::DeadlineExceeded)))
        },
        completed = root.lease.guard(root.clone().execute()) => match completed {
            Some(Ok(outcome)) => Ok(Some(outcome)),
            Some(Err(TaskStoreError::Unavailable)) | None => Ok(None),
            Some(Err(error)) => Err(error),
        },
    }
}

async fn watch(root: &GraphExecution) -> Result<(), TaskStoreError> {
    let settings = &root.shared.settings;
    while renew_if_due(root).await {
        let snapshot = root.lease.store.inspect(root.lease.token.id);
        match tokio::time::timeout(settings.control_deadline, snapshot).await {
            Ok(Ok(snapshot))
                if snapshot
                    .as_ref()
                    .is_none_or(|snapshot| snapshot.lease != Some(root.lease.token)) =>
            {
                break;
            }
            Ok(Ok(_)) => {}
            error => storage_error(root, StorageOperation::Inspect, error)?,
        }
        tokio::select! {
            () = root.lease.revoked.cancelled() => break,
            () = tokio::time::sleep(settings.storage_poll_interval) => {},
        }
    }
    Ok(())
}

async fn renew_if_due(root: &GraphExecution) -> bool {
    if !root.lease.is_live() || root.shared.stopping.load(Ordering::Acquire) {
        return false;
    }
    let duration = root.shared.settings.storage_lease_duration;
    if Instant::now() >= root.lease.valid_until() - duration + duration / 3 {
        root.lease.renew(duration).await != Renewal::Lost
    } else {
        true
    }
}

fn encode(
    root: &GraphExecution,
    status: TaskStatus,
    outcome: StoredOutcome,
) -> (TaskStatus, bytes::Bytes) {
    crate::graph::result::encode(
        root.target.kind,
        root.target.runner.version(),
        status,
        outcome,
        root.envelope.result_limit,
    )
}

fn storage_error<T>(
    root: &GraphExecution,
    operation: StorageOperation,
    result: Result<Result<T, TaskStoreError>, tokio::time::error::Elapsed>,
) -> Result<(), TaskStoreError> {
    root.shared.metrics.record_storage_error(operation);
    if let Ok(Err(error)) = result {
        if !matches!(
            error,
            TaskStoreError::Unavailable | TaskStoreError::CommitUnknown(_)
        ) {
            return Err(error);
        }
    }
    Ok(())
}
