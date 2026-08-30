use super::{CronAdmissionDone, CronPending};
use crate::runtime::{admit_encoded_root, EncodedRoot, RuntimeShared};
use crate::{IdempotencyKey, TaskId, TaskOrigin};
use std::sync::Arc;
use std::time::SystemTime;
use tokio::time::Instant;

pub(crate) async fn admit_occurrence(
    shared: Arc<RuntimeShared>,
    mut pending: CronPending,
) -> CronAdmissionDone {
    let slot = tokio::select! {
        biased;
        acquired = shared.cron.occurrence_slots.clone().acquire_owned() => acquired.ok(),
        _ = pending.record.cancelled() => None,
    };
    let Some(slot) = slot else {
        shared.cron.abandon(&pending.record);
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
    };
    let admission_deadline = Instant::now() + shared.settings.admission_deadline;
    let admitted = tokio::select! {
        biased;
        admitted = admit_encoded_root(&shared, root, admission_deadline) => admitted.ok(),
        _ = pending.record.cancelled() => None,
    };
    let Some(admitted) = admitted else {
        shared.cron.abandon(&pending.record);
        shared.notify.notify_one();
        return CronAdmissionDone::Retry;
    };
    shared.cron.publish(&pending, &admitted.entry, slot);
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
