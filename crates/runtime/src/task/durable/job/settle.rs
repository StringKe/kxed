use super::Ran;
use crate::task::durable::failure::{record_error, release};
use crate::task::durable::finish::{persisted, FinishAttempts};
use crate::task::durable::followers::Successors;
use crate::task::durable::{ExecutionLease, Renewal};
use crate::task::entry::{Entry, ResultSnapshot};
use crate::task::metrics::StorageOperation;
use crate::task::runtime::RuntimeShared;
use crate::task::storage::{Inspection, TaskStoreError};
use crate::task::TaskStatus;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use tokio::time::Instant;

pub(super) struct OwnedEntry {
    pub shared: Arc<RuntimeShared>,
    pub entry: Arc<Entry>,
    pub lease: Arc<ExecutionLease>,
    pub dead_letter: bool,
    pub successors: Successors,
}

impl Drop for OwnedEntry {
    fn drop(&mut self) {
        self.lease.revoke();
        self.shared.cancel(&self.entry);
        self.shared.retire_stored(&self.entry);
    }
}

pub(super) async fn settle(
    owned: &OwnedEntry,
    signals: &crate::task::durable::signals::Signals,
) -> Result<Ran, TaskStoreError> {
    let settings = &owned.shared.settings;
    let mut renewal = Instant::now() + settings.storage_lease_duration / 3;
    let mut result = None;
    // 别处提交的取消经完成提示唤醒查询；提示丢失时由续租返回 Lost 兜底，执行期间不逐任务轮询存储。
    let mut hinted = signals.subscribe(owned.entry.id);
    let mut inspect = true;
    let mut finishes = FinishAttempts::default();
    loop {
        if !owned.lease.is_live() || owned.shared.stopping.load(Ordering::Acquire) {
            break;
        }
        if Instant::now() >= renewal {
            renewal = Instant::now()
                + match owned.lease.renew(settings.storage_lease_duration).await {
                    Renewal::Extended => settings.storage_lease_duration / 3,
                    Renewal::Unconfirmed => settings.storage_retry_backoff(),
                    Renewal::Lost => break,
                };
        }
        let changed = owned.entry.changed.notified();
        tokio::pin!(changed);
        changed.as_mut().enable();
        if result.is_none() {
            result = owned.lease.outcome();
        }
        if result.is_none() {
            match owned.entry.result_snapshot() {
                ResultSnapshot::Pending => {}
                ResultSnapshot::Stored { wire, .. } => result = Some((owned.entry.status(), wire)),
                ResultSnapshot::Expired => break,
            }
        }
        if let Some((status, wire)) = &result {
            // 停机和租约撤销只停止本次执行，不能覆盖数据库里仍可恢复的任务。
            if matches!(status, TaskStatus::Cancelled | TaskStatus::Lost) {
                break;
            }
            let followed = owned.successors.admissions(owned.entry.id, *status, wire);
            let (status, retention) = persisted(*status, owned.dead_letter, settings);
            let finish = owned.lease.store.finish_with(
                owned.lease.token,
                status,
                wire.clone(),
                retention,
                followed.admissions.clone(),
            );
            match tokio::time::timeout(settings.control_timeout(), finish).await {
                Ok(Ok(won)) => {
                    let store = &*owned.lease.store;
                    let committed = (status, wire);
                    let limit = settings.control_timeout();
                    if finishes
                        .has_won(won, store, owned.lease.token, committed, limit)
                        .await
                    {
                        followed.wake(signals);
                        owned.shared.record_terminal(&owned.entry, status);
                        return Ok(Ran::Settled);
                    }
                    return Ok(Ran::Released);
                }
                error => {
                    finishes.observe(&error);
                    storage_error(owned, StorageOperation::Finish, error)?
                }
            }
        } else if std::mem::take(&mut inspect) {
            let snapshot = owned.lease.store.inspect(owned.entry.id);
            match tokio::time::timeout(settings.control_timeout(), snapshot).await {
                Ok(Ok(Inspection::Found(snapshot)))
                    if snapshot.lease == Some(owned.lease.token) => {}
                Ok(Ok(_)) => break,
                error => {
                    inspect = true;
                    storage_error(owned, StorageOperation::Inspect, error)?;
                }
            }
        }
        // 结果已在手时走到这里只可能是 finish 暂时失败，没有变更通知能唤醒重试。
        let wake = if result.is_some() || inspect {
            renewal.min(Instant::now() + settings.storage_retry_backoff())
        } else {
            renewal
        };
        tokio::select! {
            biased;
            () = owned.lease.revoked.cancelled() => break,
            () = &mut changed, if result.is_none() => {},
            () = hinted.changed(), if result.is_none() => inspect = true,
            () = tokio::time::sleep_until(wake) => {},
        }
    }
    owned.lease.revoke();
    owned.shared.cancel(&owned.entry);
    stopped(owned).await;
    if owned.shared.stopping.load(Ordering::Acquire) {
        // 结果已在手时停机先提交终态；仍未确认就保留 started 交还，下一个 owner 按接管计 attempt，不当作未开始重跑。
        let mut in_hand = false;
        if let Some((status, wire)) = result.or_else(|| owned.lease.outcome()) {
            if !matches!(status, TaskStatus::Cancelled | TaskStatus::Lost) {
                in_hand = true;
                let store = &*owned.lease.store;
                let followed = owned.successors.admissions(owned.entry.id, status, &wire);
                let (status, retention) = persisted(status, owned.dead_letter, settings);
                let admissions = followed.admissions.clone();
                let finish = store.finish_with(
                    owned.lease.token,
                    status,
                    wire.clone(),
                    retention,
                    admissions,
                );
                match tokio::time::timeout(settings.control_timeout(), finish).await {
                    Ok(Ok(won)) => {
                        let (lease, limit) = (owned.lease.token, settings.control_timeout());
                        if finishes
                            .has_won(won, store, lease, (status, &wire), limit)
                            .await
                        {
                            followed.wake(signals);
                            owned.shared.record_terminal(&owned.entry, status);
                            return Ok(Ran::Settled);
                        }
                        return Ok(Ran::Released);
                    }
                    error => storage_error(owned, StorageOperation::Finish, error)?,
                }
            }
        }
        if !in_hand || owned.lease.is_checkpoint_unconfirmed() {
            owned.lease.interrupt().await;
        }
    } else if owned.lease.is_checkpoint_unconfirmed() {
        // begin 或 retry 检查点可能已落库但应答丢失：交还前按已登记检查点写回，避免下一 owner 误判接管或重跑低序号 attempt。
        owned.lease.interrupt().await;
    }
    if let Some(error) = owned.lease.failure() {
        return Err(error);
    }
    release(&owned.shared, &*owned.lease.store, owned.lease.token).await;
    if owned.lease.is_stalled() {
        return Err(TaskStoreError::Unavailable);
    }
    Ok(Ran::Released)
}

/// 释放或写回记录前等本机 handler 停下，否则下一个 owner 的 attempt 可能与它重叠；等待以控制时限为界。
async fn stopped(owned: &OwnedEntry) {
    let terminal = async {
        loop {
            let changed = owned.entry.changed.notified();
            tokio::pin!(changed);
            changed.as_mut().enable();
            if owned.entry.status().is_terminal() {
                return;
            }
            changed.await;
        }
    };
    let deadline = owned.shared.settings.control_timeout();
    if tokio::time::timeout(deadline, terminal).await.is_err() {
        tracing::warn!(task_id = %owned.entry.id, ?deadline, "durable Task handler did not stop within the control timeout; its attempt may overlap the next owner");
    }
}

fn storage_error<T>(
    owned: &OwnedEntry,
    operation: StorageOperation,
    result: Result<Result<T, TaskStoreError>, tokio::time::error::Elapsed>,
) -> Result<(), TaskStoreError> {
    owned.shared.metrics.record_storage_error(operation);
    record_error(&result).map_or(Ok(()), Err)
}
