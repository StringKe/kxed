use super::GraphExecution;
use crate::task::TaskStatus;
use crate::task::durable::Renewal;
use crate::task::durable::envelope::system_instant;
use crate::task::durable::finish::FinishAttempts;
use crate::task::durable::followers::Successors;
use crate::task::durable::job::Ran;
use crate::task::entry::StoredOutcome;
use crate::task::metrics::{GraphPhase, StorageOperation};
use crate::task::storage::{Inspection, TaskStoreError};
use std::sync::Arc;
use std::sync::atomic::Ordering;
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

pub(super) async fn run(root: Arc<GraphExecution>) -> Result<Ran, TaskStoreError> {
    let _owner = Owner(root.clone());
    let settings = &root.shared.settings;
    let started = Instant::now();
    // 执行 future 必须先释放事务，终态提交才能取得同一 root 的锁。
    let outcome = execute(&root).await?;
    let in_hand = outcome.is_some();
    if let Some((status, outcome)) = outcome {
        let _phase = root.shared.metrics.graph_phase(GraphPhase::Settle);
        let panicked = matches!(outcome, StoredOutcome::FailedPanic);
        let (status, wire) = encode(&root, status, outcome);
        let followers = root.envelope.followers.clone();
        let successors = Successors::new(followers, None, root.actor.clone(), None);
        let mut finishes = FinishAttempts::default();
        loop {
            // 停机时结果已在手仍提交一次：写回未开始会让下一个 owner 重跑整张图的 reduce。
            let last = renew_if_due(&root).await == Renewal::Lost;
            if last && !root.shared.stopping.load(Ordering::Acquire) {
                break;
            }
            let followed = successors.admissions(root.lease.token.id, status, &wire);
            let finish = root.lease.store.finish_with(
                root.lease.token,
                status,
                wire.clone(),
                settings.result_ttl,
                followed.admissions.clone(),
            );
            match tokio::time::timeout(settings.control_timeout(), finish).await {
                Ok(Ok(won)) => {
                    let (store, lease) = (&*root.lease.store, root.lease.token);
                    let limit = settings.control_timeout();
                    if finishes
                        .has_won(won, store, lease, (status, &wire), limit)
                        .await
                    {
                        followed.wake(&root.signals);
                        root.shared.metrics.record_terminal(
                            root.target.name,
                            root.envelope.mode,
                            status,
                            started.elapsed(),
                        );
                        crate::task::durable::SettledTask {
                            id: root.lease.token.id,
                            name: root.target.name,
                            status,
                            panicked,
                            runner: &*root.target.runner,
                            wire: &wire,
                        }
                        .report();
                        return Ok(Ran::Settled);
                    }
                    return Ok(Ran::Released);
                }
                error => {
                    finishes.observe(&error);
                    storage_error(&root, StorageOperation::Finish, error)?
                }
            }
            if last {
                break;
            }
            tokio::select! {
                () = root.lease.revoked.cancelled() => {},
                () = tokio::time::sleep(settings.storage_retry_backoff()) => {},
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
            // 停机打断的 mapper/reducer 或未确认的 started 检查点在交还前重置为未开始；结果已在手而终态未确认时保留 started 供下一 owner 计入接管。
            let stopping = root.shared.stopping.load(Ordering::Acquire);
            if (stopping && !in_hand) || root.lease.is_checkpoint_unconfirmed() {
                root.lease.interrupt().await;
            }
            super::super::failure::release(&root.shared, &*root.lease.store, root.lease.token)
                .await;
            Ok(Ran::Released)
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
            Some(Err(TaskStoreError::Unavailable | TaskStoreError::Overloaded)) | None => Ok(None),
            Some(Err(error)) => Err(error),
        },
    }
}

async fn watch(root: &GraphExecution) -> Result<(), TaskStoreError> {
    let settings = &root.shared.settings;
    // 与 Normal 执行相同：取消经 root 的完成提示唤醒查询，提示丢失时由续租返回 Lost 兜底。
    let mut hinted = root.signals.subscribe(root.lease.token.id);
    let mut inspect = true;
    loop {
        let renewal = renew_if_due(root).await;
        if renewal == Renewal::Lost {
            break;
        }
        if std::mem::take(&mut inspect) {
            let snapshot = root.lease.store.inspect(root.lease.token.id);
            match tokio::time::timeout(settings.control_timeout(), snapshot).await {
                Ok(Ok(Inspection::Found(snapshot))) if snapshot.lease == Some(root.lease.token) => {
                }
                Ok(Ok(_)) => break,
                error => {
                    inspect = true;
                    storage_error(root, StorageOperation::Inspect, error)?;
                }
            }
        }
        // 续租未确认或查询暂时失败时按短退避重试；其余情况睡到下一次续租时刻。
        let duration = settings.storage_lease_duration;
        let wake = if renewal == Renewal::Unconfirmed || inspect {
            Instant::now() + settings.storage_retry_backoff()
        } else {
            root.lease.valid_until() - duration + duration / 3
        };
        tokio::select! {
            () = root.lease.revoked.cancelled() => break,
            () = hinted.changed() => inspect = true,
            () = tokio::time::sleep_until(wake) => {},
        }
    }
    Ok(())
}

/// 租约失效或停机时返回 `Lost`，未到续租时刻返回 `Extended`。
async fn renew_if_due(root: &GraphExecution) -> Renewal {
    if !root.lease.is_live() || root.shared.stopping.load(Ordering::Acquire) {
        return Renewal::Lost;
    }
    let duration = root.shared.settings.storage_lease_duration;
    if Instant::now() >= root.lease.valid_until() - duration + duration / 3 {
        root.lease.renew(duration).await
    } else {
        Renewal::Extended
    }
}

fn encode(
    root: &GraphExecution,
    status: TaskStatus,
    outcome: StoredOutcome,
) -> (TaskStatus, bytes::Bytes) {
    crate::task::graph::result::encode(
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
    if let Ok(Err(error)) = result
        && !error.is_transient()
    {
        return Err(error);
    }
    Ok(())
}
