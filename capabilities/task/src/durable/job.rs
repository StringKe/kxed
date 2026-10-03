use super::envelope::{due_instant, system_instant, Envelope, MAX_TAKEOVERS};
use super::failure::{record_error, release};
use super::finish::FinishAttempts;
use super::{ExecutionLease, Renewal};
use crate::codec::encode_bounded;
use crate::entry::{Entry, ResultSnapshot, StoredOutcome, StoredResult};
use crate::metrics::StorageOperation;
use crate::registry::Registry;
use crate::runtime::{
    admit_encoded_root, deadline_after, EncodedRoot, InflightGuard, RuntimeShared,
};
use crate::storage::{StoredTask, TaskStore, TaskStoreError};
use crate::{TaskFuture, TaskMode, TaskStatus, TaskSubmitError};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use tokio::time::Instant;

struct OwnedEntry {
    shared: Arc<RuntimeShared>,
    entry: Arc<Entry>,
    lease: Arc<ExecutionLease>,
}

impl Drop for OwnedEntry {
    fn drop(&mut self) {
        self.lease.revoke();
        self.shared.cancel(&self.entry);
        self.shared.retire_stored(&self.entry);
    }
}

/// 只有本机确认提交了终态才返回 `Settled`；另两种不发完成提示。
pub(super) enum Ran {
    Settled,
    Released,
    Rejected(TaskSubmitError),
}

pub(super) fn run(
    shared: Arc<RuntimeShared>,
    registry: Arc<Registry>,
    store: Arc<dyn TaskStore>,
    signals: Arc<super::signals::Signals>,
    record: StoredTask,
    claimed_at: Instant,
    memory: Option<crate::capacity::ByteLease>,
) -> TaskFuture<'static, Result<Ran, TaskStoreError>> {
    let inflight = InflightGuard::new(shared.inflight.clone(), shared.idle.clone());
    Box::pin(async move {
        let _inflight = inflight;
        let token = record.lease.ok_or(TaskStoreError::CorruptRecord)?;
        let admission = record.admission;
        let declaration = admission.task_type;
        let actor = admission.actor;
        let target = registry
            .cron_target(declaration.kind, &declaration.identity, declaration.version)
            .ok_or(TaskStoreError::CorruptRecord)?;
        let mut envelope = Envelope::decode(&admission.input)?;
        if target.runner.mode() != envelope.mode
            || envelope.payload.len() > target.max_input_bytes
            || envelope.result_limit > target.max_result_bytes
        {
            return Err(TaskStoreError::CorruptRecord);
        }
        let options = envelope.options()?;
        let due = due_instant(admission.due_unix_millis)?;
        let deadline = envelope.deadline.map(system_instant).transpose()?;
        // 上一个 owner 开始了用户代码却没结算（进程崩溃或租约丢失）：接管重跑记为新 attempt。
        // 本地信封记成未开始的新 attempt，本机没有运行就交还时存储仍保留 started，由下一个 owner 计这次接管。
        let takeover = envelope.started;
        if takeover {
            envelope.attempt += 1;
            envelope.started = false;
            envelope.handoffs = 0;
        }
        let lease = ExecutionLease::new(
            store.clone(),
            token,
            envelope.clone(),
            claimed_at + shared.settings.storage_lease_duration,
            shared.settings.control_deadline,
            shared.settings.storage_retry_backoff(),
            shared.metrics.clone(),
            shared.lease_stop.child_token(),
        );
        if !lease.is_live() {
            return Ok(Ran::Released);
        }
        // 接管次数有界，否则每次都让进程崩溃的 handler、mapper 或 reducer 会被无限重领；图 root 不重试，只有一次 attempt。
        let attempts = match envelope.mode {
            TaskMode::Normal => envelope.retry.max_attempts(),
            TaskMode::Map | TaskMode::MapReduce => 1,
        };
        if takeover && envelope.attempt >= attempts + MAX_TAKEOVERS {
            let lost = StoredResult {
                kind: declaration.kind,
                version: declaration.version,
                outcome: StoredOutcome::Lost,
            };
            let wire = encode_bounded(&lost, envelope.result_limit).unwrap_or_default();
            let finish = store.finish(token, TaskStatus::Lost, wire, shared.settings.result_ttl);
            lease.revoke();
            let result = tokio::time::timeout(shared.settings.control_deadline, finish).await;
            return match result {
                Ok(Ok(true)) => {
                    let mode = envelope.mode;
                    shared
                        .metrics
                        .record_settled(mode, TaskStatus::Lost, claimed_at.elapsed());
                    tracing::warn!(task_id = %admission.id, attempt = envelope.attempt, "durable Task exhausted its takeovers after repeated owner loss and is settled as Lost");
                    Ok(Ran::Settled)
                }
                Ok(Ok(false)) => Ok(Ran::Released),
                _ => {
                    shared
                        .metrics
                        .record_storage_error(StorageOperation::Finish);
                    record_error(&result).map_or(Ok(Ran::Released), Err)
                }
            };
        }
        if envelope.mode != TaskMode::Normal {
            return super::graph::run(
                shared,
                target,
                envelope,
                lease,
                signals,
                memory.ok_or(TaskStoreError::CorruptRecord)?,
                actor,
            )
            .await;
        }
        let attempt = envelope.attempt;
        let root = EncodedRoot {
            fixed_id: Some(admission.id),
            kind: declaration.kind,
            identity: target.identity,
            version: declaration.version,
            type_id: target.type_id,
            payload: envelope.payload,
            runner: target.runner,
            origin: envelope.origin,
            scheduled: due > Instant::now(),
            due,
            deadline,
            context_deadline: envelope.deadline,
            options,
            durable: Some(lease.clone()),
            attempt,
            actor,
        };
        let limit = deadline_after(shared.settings.admission_deadline).min(lease.valid_until());
        let admitted = match admit_encoded_root(&shared, root, limit).await {
            Ok(admitted) => admitted,
            Err(error) => {
                lease.revoke();
                release(&shared, &*store, token).await;
                return Ok(Ran::Rejected(error));
            }
        };
        let owned = OwnedEntry {
            shared,
            entry: admitted.entry,
            lease,
        };
        settle(&owned, &signals).await
    })
}

async fn settle(
    owned: &OwnedEntry,
    signals: &super::signals::Signals,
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
            let finish = owned.lease.store.finish(
                owned.lease.token,
                *status,
                wire.clone(),
                settings.result_ttl,
            );
            match tokio::time::timeout(settings.control_deadline, finish).await {
                Ok(Ok(won)) => {
                    let store = &*owned.lease.store;
                    let committed = (*status, wire);
                    let limit = settings.control_deadline;
                    if finishes
                        .won(won, store, owned.entry.id, committed, limit)
                        .await
                    {
                        owned.shared.record_settled(&owned.entry, *status);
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
            match tokio::time::timeout(settings.control_deadline, snapshot).await {
                Ok(Ok(snapshot))
                    if snapshot
                        .as_ref()
                        .is_none_or(|snapshot| snapshot.lease != Some(owned.lease.token)) =>
                {
                    break
                }
                Ok(Ok(_)) => {}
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
                let finish =
                    store.finish(owned.lease.token, status, wire.clone(), settings.result_ttl);
                match tokio::time::timeout(settings.control_deadline, finish).await {
                    Ok(Ok(won)) => {
                        let (id, limit) = (owned.entry.id, settings.control_deadline);
                        if finishes.won(won, store, id, (status, &wire), limit).await {
                            owned.shared.record_settled(&owned.entry, status);
                            return Ok(Ran::Settled);
                        }
                        return Ok(Ran::Released);
                    }
                    error => storage_error(owned, StorageOperation::Finish, error)?,
                }
            }
        }
        if !in_hand || owned.lease.checkpoint_unconfirmed() {
            owned.lease.interrupt().await;
        }
    } else if owned.lease.checkpoint_unconfirmed() {
        // begin 或 retry 检查点可能已提交而确认丢失：交还前按登记的检查点写回，否则下一个 owner 计成接管或重跑旧 attempt。
        owned.lease.interrupt().await;
    }
    if let Some(error) = owned.lease.failure() {
        return Err(error);
    }
    release(&owned.shared, &*owned.lease.store, owned.lease.token).await;
    if owned.lease.stalled() {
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
    let deadline = owned.shared.settings.control_deadline;
    if tokio::time::timeout(deadline, terminal).await.is_err() {
        tracing::warn!(task_id = %owned.entry.id, ?deadline, "durable Task handler did not stop within the control deadline; its attempt may overlap the next owner");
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
