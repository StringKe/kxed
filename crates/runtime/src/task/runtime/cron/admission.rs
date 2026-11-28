use super::{CronAdmissionDone, CronPending};
use crate::task::cron::schedule_id::{occurrence_key, occurrence_task_id};
use crate::task::metrics::CronOccurrenceOutcome;
use crate::task::runtime::{admit_encoded_root, EncodedRoot, RuntimeShared};
use crate::task::{TaskOrigin, TaskSubmitError};
use std::sync::Arc;
use std::time::SystemTime;
use tokio::time::Instant;

/// admission 失败分类：容量类保住 cursor 退避重试，其余瞬时错误跳过本次 occurrence，永久错误停用整条 schedule。
enum AdmissionFailure {
    Capacity,
    Transient,
    Permanent,
}

/// cron 模板已在 `schedule_cron` 校验过语法与载荷，occurrence admission 阶段按运行期容量/时序与结构性错误归类。
fn classify(error: &TaskSubmitError) -> AdmissionFailure {
    match error {
        // Closed 时 record 已置为非 active，IdempotencyConflict 原地重试会在 TTL 内活锁。
        TaskSubmitError::AdmissionTimeout | TaskSubmitError::ResultsFull => {
            AdmissionFailure::Capacity
        }
        TaskSubmitError::Closed
        | TaskSubmitError::IdempotencyConflict
        | TaskSubmitError::Storage(_) => AdmissionFailure::Transient,
        TaskSubmitError::TooLarge
        | TaskSubmitError::ForbiddenOrigin
        | TaskSubmitError::CancelledBeforeAdmission
        | TaskSubmitError::NoExecutor
        | TaskSubmitError::InvalidTrigger(_)
        | TaskSubmitError::InvalidOptions(_)
        | TaskSubmitError::TransactionUnsupported
        | TaskSubmitError::Serialization => AdmissionFailure::Permanent,
    }
}

pub(crate) async fn admit_occurrence(
    shared: Arc<RuntimeShared>,
    mut pending: CronPending,
) -> CronAdmissionDone {
    // occurrence 槽位只做非阻塞获取，避免挂起阻塞其它 schedule 的触发与翻转检测。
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
        pending.record.task,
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
        name: pending.record.task,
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
        actor: kxed_core::audit::Actor::cron(),
        trace: Default::default(),
    };
    let admission_deadline =
        crate::task::runtime::deadline_after(shared.settings.admission_timeout);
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
