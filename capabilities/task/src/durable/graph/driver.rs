use super::GraphExecution;
use crate::durable::envelope::system_instant;
use crate::entry::StoredOutcome;
use crate::metrics::StorageOperation;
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
    let deadline = root.envelope.deadline.map(system_instant).transpose()?;
    let execution = root.lease.guard(root.clone().execute());
    tokio::pin!(execution);
    let mut renewal = Instant::now() + settings.storage_lease_duration / 3;
    let mut inspect = Instant::now();
    let mut result = None;
    loop {
        if !root.lease.is_live() || root.shared.stopping.load(Ordering::Acquire) {
            break;
        }
        if Instant::now() >= renewal {
            if !root.lease.renew(settings.storage_lease_duration).await {
                break;
            }
            renewal = Instant::now() + settings.storage_lease_duration / 3;
        }
        if result.is_none() && deadline.is_some_and(|deadline| Instant::now() >= deadline) {
            root.cancellation.cancel();
            result = Some(encode(
                &root,
                TaskStatus::DeadlineExceeded,
                StoredOutcome::DeadlineExceeded,
            ));
        }
        if let Some((status, wire)) = &result {
            let finish = root.lease.store.finish(
                root.lease.token,
                *status,
                wire.clone(),
                settings.result_ttl,
            );
            match tokio::time::timeout(settings.control_deadline, finish).await {
                Ok(Ok(won)) => {
                    if won {
                        root.shared
                            .metrics
                            .record_terminal(root.envelope.mode, *status);
                        root.shared.metrics.record_duration(started.elapsed());
                    }
                    return Ok(());
                }
                error => storage_error(&root, StorageOperation::Finish, error)?,
            }
        } else if Instant::now() >= inspect {
            let snapshot = root.lease.store.inspect(root.lease.token.id);
            match tokio::time::timeout(settings.control_deadline, snapshot).await {
                Ok(Ok(snapshot))
                    if snapshot
                        .as_ref()
                        .is_none_or(|snapshot| snapshot.lease != Some(root.lease.token)) =>
                {
                    break
                }
                Ok(Ok(_)) => {}
                error => storage_error(&root, StorageOperation::Inspect, error)?,
            }
            inspect = Instant::now() + settings.storage_poll_interval;
        }
        let wake = renewal.min(Instant::now() + settings.storage_poll_interval);
        let wake = if result.is_none() {
            deadline.map_or(wake, |deadline| deadline.min(wake))
        } else {
            wake
        };
        tokio::select! {
            biased;
            () = root.lease.revoked.cancelled() => break,
            completed = &mut execution, if result.is_none() => match completed {
                Some(Ok((status, outcome))) => result = Some(encode(&root, status, outcome)),
                Some(Err(TaskStoreError::Unavailable)) | None => break,
                Some(Err(error)) => return Err(error),
            },
            () = tokio::time::sleep_until(wake) => {},
        }
    }
    super::super::job::release(&root.shared, &*root.lease.store, root.lease.token).await;
    let failure = *root
        .failure
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    match failure.or(root.lease.failure()) {
        Some(error) => Err(error),
        None => Ok(()),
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
