use super::ExecutionLease;
use super::envelope::{Envelope, MAX_TAKEOVERS, due_instant, system_instant};
use super::failure::{record_error, release};
use super::finish::persisted;
use crate::task::codec::encode_bounded;
use crate::task::durable::followers::{Hook, Successors};
use crate::task::entry::{StoredOutcome, StoredResult};
use crate::task::metrics::StorageOperation;
use crate::task::registry::Registry;
use crate::task::runtime::{
    EncodedRoot, InflightGuard, RuntimeShared, admit_encoded_root, deadline_after,
};
use crate::task::storage::StoredTaskType;
use crate::task::storage::{StoredTask, TaskLease, TaskStore, TaskStoreError};
use crate::task::{TaskFuture, TaskMode, TaskOrigin, TaskStatus, TaskSubmitError};
use settle::{OwnedEntry, settle};
use std::sync::Arc;
use tokio::time::Instant;
use tracing::Instrument;

mod settle;
mod unexplained;

/// 钩子载荷里 CBOR 映射与两个字节串的头部开销上限。
const HOOK_OVERHEAD: usize = 64;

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
    memory: Option<crate::task::capacity::ByteLease>,
) -> TaskFuture<'static, Result<Ran, TaskStoreError>> {
    let inflight = InflightGuard::new(shared.inflight.clone(), shared.idle.clone());
    Box::pin(async move {
        let _in_flight = inflight;
        let token = record.lease.ok_or(TaskStoreError::CorruptRecord)?;
        if let Some(format) = super::envelope::foreign_format(&record.admission.input) {
            unexplained::foreign(&shared, token, &record.admission.task_type, format);
            return Ok(Ran::Released);
        }
        let interpreted = match interpret(&registry, &record) {
            Err(TaskStoreError::CorruptRecord) => {
                let task_type = &record.admission.task_type;
                let dead_letter = registry
                    .cron_target(task_type.kind, &task_type.name, task_type.version)
                    .is_some_and(|target| target.dead_letter);
                return unexplained::record(&shared, &*store, token, task_type, dead_letter).await;
            }
            interpreted => interpreted?,
        };
        let job = Job {
            shared,
            store,
            signals,
            token,
            claimed_at,
            memory,
        };
        job.execute(record, interpreted).await
    })
}

/// 按本地注册表解码得到的执行目标、信封、选项与调度时刻；仅此处解码或校验不匹配计为「无法解释」。
struct Interpreted {
    target: crate::task::registry::CronTarget,
    envelope: Envelope,
    options: crate::task::TaskOptions,
    due: Instant,
    deadline: Option<Instant>,
}

fn interpret(registry: &Registry, record: &StoredTask) -> Result<Interpreted, TaskStoreError> {
    let admission = &record.admission;
    let declaration = &admission.task_type;
    let target = registry
        .cron_target(declaration.kind, &declaration.name, declaration.version)
        .ok_or(TaskStoreError::CorruptRecord)?;
    let envelope = Envelope::decode(&admission.input)?;
    // failed 钩子的载荷是父记录的输入加上它的失败结果。
    let input_limit = match envelope.origin {
        TaskOrigin::Failed(_) => target.max_input_bytes + target.max_result_bytes + HOOK_OVERHEAD,
        _ => target.max_input_bytes,
    };
    if target.runner.mode() != envelope.mode
        || envelope.payload.len() > input_limit
        || envelope.result_limit > target.max_result_bytes
    {
        return Err(TaskStoreError::CorruptRecord);
    }
    Ok(Interpreted {
        options: envelope.options()?.with_priority(admission.priority),
        due: due_instant(admission.due_unix_ms)?,
        deadline: envelope.deadline.map(system_instant).transpose()?,
        target,
        envelope,
    })
}

struct Job {
    shared: Arc<RuntimeShared>,
    store: Arc<dyn TaskStore>,
    signals: Arc<super::signals::Signals>,
    token: TaskLease,
    claimed_at: Instant,
    memory: Option<crate::task::capacity::ByteLease>,
}

impl Job {
    async fn execute(
        self,
        record: StoredTask,
        interpreted: Interpreted,
    ) -> Result<Ran, TaskStoreError> {
        let Self {
            shared,
            store,
            signals,
            token,
            claimed_at,
            memory,
        } = self;
        let admission = record.admission;
        let declaration = admission.task_type;
        let actor = admission.actor;
        let Interpreted {
            target,
            mut envelope,
            options,
            due,
            deadline,
        } = interpreted;
        let trace =
            crate::task::runtime::RunTrace::claimed(admission.trace, &token, admission.due_unix_ms)
                .with_request_id(envelope.request_id.clone());
        // 前一 owner 已启动用户代码但未完成结算（崩溃或租约丢失）时计入接管并递增 attempt；本地重置 started 为 false，若本机未运行即交还则存储仍保留 started。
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
            shared.settings.control_timeout(),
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
        if takeover && envelope.attempt >= attempts.saturating_add(MAX_TAKEOVERS) {
            let lost = StoredResult {
                kind: declaration.kind,
                version: declaration.version,
                outcome: StoredOutcome::Lost,
            };
            let wire = encode_bounded(&lost, envelope.result_limit).unwrap_or_default();
            let (status, retention) =
                persisted(TaskStatus::Lost, target.dead_letter, &shared.settings);
            let finish = store.finish(token, status, wire, retention);
            lease.revoke();
            let result = tokio::time::timeout(shared.settings.control_timeout(), finish).await;
            return match result {
                Ok(Ok(true)) => {
                    let mode = envelope.mode;
                    let elapsed = claimed_at.elapsed();
                    shared
                        .metrics
                        .record_terminal(target.name, mode, status, elapsed);
                    crate::task::durable::report_settled(target.name, status, false);
                    tracing::error!(task_id = %admission.id, name = target.name, status = status.as_str(), attempt = envelope.attempt, "durable Task exhausted its takeovers after repeated owner loss and is settled as Lost");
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
            let span = trace.run_span(target.name, admission.id, envelope.attempt);
            return Box::pin(
                super::graph::run(
                    shared,
                    target,
                    envelope,
                    lease,
                    signals,
                    memory.ok_or(TaskStoreError::CorruptRecord)?,
                    actor,
                )
                .instrument(span),
            )
            .await;
        }
        let attempt = envelope.attempt;
        let dead_letter = target.dead_letter;
        let hooked = target.failed_hook && !matches!(envelope.origin, TaskOrigin::Failed(_));
        let hook = hooked.then(|| Hook {
            parent: admission.id,
            task_type: StoredTaskType {
                kind: target.kind,
                name: target.name.to_owned(),
                version: declaration.version,
            },
            payload: envelope.payload.clone(),
            priority: admission.priority,
        });
        let followers = std::mem::take(&mut envelope.followers);
        let successors = Successors::new(followers, hook, actor.clone(), admission.trace);
        let root = EncodedRoot {
            fixed_id: Some(admission.id),
            kind: declaration.kind,
            name: target.name,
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
            trace,
        };
        let limit = deadline_after(shared.settings.admission_timeout).min(lease.valid_until());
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
            dead_letter,
            successors,
        };
        settle(&owned, &signals).await
    }
}
