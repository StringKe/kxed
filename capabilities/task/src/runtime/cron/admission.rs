use super::{CronAdmissionDone, CronPending};
use crate::metrics::CronOccurrenceOutcome;
use crate::runtime::{admit_encoded_root, EncodedRoot, RuntimeShared};
use crate::{IdempotencyKey, TaskId, TaskOrigin, TaskSubmitError};
use std::sync::Arc;
use std::time::SystemTime;
use tokio::time::Instant;

/// admission 失败按处置分三类：容量类保住 cursor 原地退避重试，
/// 其余瞬时错误放弃这一次 occurrence，永久错误停用整条 schedule。
enum AdmissionFailure {
    Capacity,
    Transient,
    Permanent,
}

/// 判定依据：cron 模板在 `schedule_cron` 时已经过 `validate_cron_for` 与 payload
/// 编码校验，occurrence admission 阶段能看到的错误只剩运行期容量/时序问题（瞬时）
/// 与结构性问题（永久，即使当前 admit_encoded_root 路径尚未产出也要归类完整）。
fn classify(error: &TaskSubmitError) -> AdmissionFailure {
    match error {
        // Closed 时 record 已被 cron.close() 置为非 active，保 cursor 没有意义；
        // IdempotencyConflict 原地重试会在 result TTL 内活锁。
        TaskSubmitError::AdmissionTimeout => AdmissionFailure::Capacity,
        TaskSubmitError::Closed
        | TaskSubmitError::IdempotencyConflict
        | TaskSubmitError::Storage(_) => AdmissionFailure::Transient,
        TaskSubmitError::TooLarge
        | TaskSubmitError::ForbiddenOrigin
        | TaskSubmitError::CancelledBeforeAdmission
        | TaskSubmitError::NoExecutor
        | TaskSubmitError::InvalidTrigger(_)
        | TaskSubmitError::InvalidOptions(_)
        | TaskSubmitError::Serialization
        | TaskSubmitError::StorageUnsupported => AdmissionFailure::Permanent,
    }
}

pub(crate) async fn admit_occurrence(
    shared: Arc<RuntimeShared>,
    mut pending: CronPending,
) -> CronAdmissionDone {
    // occurrence 槽位只做非阻塞尝试：这里一旦挂起，engine 的单一 in-flight
    // cron admission 门会把全部 schedule 的触发、cursor 推进与翻转检测一起冻住。
    let Ok(slot) = shared.cron.occurrence_slots.clone().try_acquire_owned() else {
        pending
            .record
            .hold_for_capacity(pending.scheduled, Instant::now());
        shared
            .metrics
            .record_occurrence(CronOccurrenceOutcome::Deferred);
        shared.notify.notify_one();
        return CronAdmissionDone::Retry;
    };
    let key = occurrence_key(
        pending.record.identity,
        pending.options.idempotency_key(),
        pending.occurrence_id,
    );
    pending.options.replace_idempotency_key(key);
    let timeout = pending.options.timeout();
    let deadline = timeout.and_then(|timeout| Instant::now().checked_add(timeout));
    let context_deadline = timeout.and_then(|timeout| SystemTime::now().checked_add(timeout));
    let root = EncodedRoot {
        fixed_id: Some(occurrence_task_id(pending.occurrence_id)),
        kind: pending.record.kind,
        identity: pending.record.identity,
        version: pending.record.version,
        type_id: pending.record.type_id,
        payload: pending.payload.clone(),
        runner: pending.runner.clone(),
        origin: TaskOrigin::Cron(pending.occurrence_id),
        scheduled: true,
        due: Instant::now(),
        deadline,
        context_deadline,
        options: pending.options.clone(),
        durable: None,
        attempt: 0,
    };
    let admission_deadline = crate::runtime::deadline_after(shared.settings.admission_deadline);
    let outcome = tokio::select! {
        biased;
        result = admit_encoded_root(&shared, root, admission_deadline) => Some(result),
        _ = pending.record.cancelled() => None,
    };
    let Some(outcome) = outcome else {
        shared.cron.abandon(&pending.record);
        shared.notify.notify_one();
        return CronAdmissionDone::Retry;
    };
    let admitted = match outcome {
        Ok(admitted) => admitted,
        Err(error) => {
            match classify(&error) {
                AdmissionFailure::Capacity => {
                    pending
                        .record
                        .hold_for_capacity(pending.scheduled, Instant::now());
                    shared
                        .metrics
                        .record_occurrence(CronOccurrenceOutcome::Deferred);
                }
                AdmissionFailure::Transient => {
                    pending.record.skip_admission(pending.scheduled);
                    shared
                        .metrics
                        .record_occurrence(CronOccurrenceOutcome::Skipped);
                }
                AdmissionFailure::Permanent => {
                    pending.record.reject_admission();
                    shared
                        .metrics
                        .record_occurrence(CronOccurrenceOutcome::Cancelled);
                }
            }
            shared.notify.notify_one();
            return CronAdmissionDone::Retry;
        }
    };
    let accepted = shared.cron.publish(&pending, &admitted.entry, slot);
    shared.metrics.record_occurrence(if accepted {
        CronOccurrenceOutcome::Accepted
    } else {
        CronOccurrenceOutcome::Cancelled
    });
    shared.notify.notify_one();
    CronAdmissionDone::Accepted
}

fn occurrence_task_id(id: crate::CronOccurrenceId) -> TaskId {
    let mut input = [0_u8; 28];
    input[..16].copy_from_slice(id.schedule_id().as_bytes());
    input[16..24].copy_from_slice(&id.scheduled_unix_millis().to_be_bytes());
    input[24..].copy_from_slice(&id.sequence().to_be_bytes());
    let digest = blake3::derive_key("kxed.task.cron.occurrence.task-id.v1", &input);
    let mut bytes = [0_u8; 16];
    bytes.copy_from_slice(&digest[..16]);
    TaskId::from_bytes(bytes)
}

fn occurrence_key(
    identity: &'static str,
    base: Option<&IdempotencyKey>,
    id: crate::CronOccurrenceId,
) -> IdempotencyKey {
    let mut hasher = blake3::Hasher::new_derive_key("kxed.task.cron.occurrence.idempotency.v1");
    hasher.update(&(identity.len() as u64).to_be_bytes());
    hasher.update(identity.as_bytes());
    match base {
        Some(base) => {
            hasher.update(&[1]);
            hasher.update(&(base.as_str().len() as u64).to_be_bytes());
            hasher.update(base.as_str().as_bytes());
        }
        None => {
            hasher.update(&[0]);
        }
    };
    hasher.update(id.schedule_id().as_bytes());
    hasher.update(&id.scheduled_unix_millis().to_be_bytes());
    hasher.update(&id.sequence().to_be_bytes());
    IdempotencyKey::new(format!("cron:{}", hasher.finalize().to_hex()))
        .expect("Cron occurrence key has a fixed valid bound")
}
