use crate::cron::CronScheduleId;
use crate::{CronOccurrenceId, IdempotencyKey, TaskId, TaskOptions};

/// `CronScheduleId` 必须是 `(identity, VERSION, normalized 表达式, payload,
/// options)` 的纯函数：只有这样，N 个进程各自接纳同一条 schedule 时才会算出
/// 同一个 id，HRW owner 判定、跨进程宣告去重与幂等命中才有意义。
pub(crate) fn derive_schedule_id_parts(
    identity: &str,
    version: u32,
    normalized: &str,
    payload: &[u8],
    options: &TaskOptions,
) -> CronScheduleId {
    let mut hasher = blake3::Hasher::new_derive_key("kxed.task.cron.schedule-id.v1");
    hasher.update(&(identity.len() as u64).to_be_bytes());
    hasher.update(identity.as_bytes());
    hasher.update(&version.to_be_bytes());
    hasher.update(&(normalized.len() as u64).to_be_bytes());
    hasher.update(normalized.as_bytes());
    hasher.update(blake3::hash(payload).as_bytes());
    hasher.update(options.cron_identity_digest().as_bytes());
    let digest = hasher.finalize();
    let mut bytes = [0_u8; 16];
    bytes.copy_from_slice(&digest.as_bytes()[..16]);
    CronScheduleId::from_bytes(bytes)
}

pub(crate) fn occurrence_task_id(id: CronOccurrenceId) -> TaskId {
    let digest = blake3::derive_key(
        "kxed.task.cron.occurrence.task-id.v1",
        &occurrence_bytes(id),
    );
    let mut bytes = [0_u8; 16];
    bytes.copy_from_slice(&digest[..16]);
    TaskId::from_bytes(bytes)
}

pub(crate) fn stored_occurrence_task_id(id: CronOccurrenceId, incarnation: [u8; 16]) -> TaskId {
    let mut hasher = blake3::Hasher::new_derive_key("kxed.task.cron.persisted-task-id.v1");
    hasher.update(&incarnation);
    hasher.update(&occurrence_bytes(id));
    let mut bytes = [0_u8; 16];
    bytes.copy_from_slice(&hasher.finalize().as_bytes()[..16]);
    TaskId::from_bytes(bytes)
}

fn occurrence_bytes(id: CronOccurrenceId) -> [u8; 28] {
    let mut input = [0_u8; 28];
    input[..16].copy_from_slice(id.schedule_id().as_bytes());
    input[16..24].copy_from_slice(&id.scheduled_unix_millis().to_be_bytes());
    input[24..].copy_from_slice(&id.sequence().to_be_bytes());
    input
}

pub(crate) fn occurrence_key(
    identity: &str,
    base: Option<&IdempotencyKey>,
    id: CronOccurrenceId,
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
    hasher.update(&occurrence_bytes(id));
    IdempotencyKey::new(format!("cron:{}", hasher.finalize().to_hex()))
        .expect("Cron occurrence key has a fixed valid bound")
}

#[cfg(test)]
mod tests {
    use super::derive_schedule_id_parts;
    use crate::TaskOptions;

    const IDENTITY: &str = "test.cron-identity.probe";

    #[test]
    fn same_inputs_derive_the_same_id() {
        let options = TaskOptions::default();
        let left = derive_schedule_id_parts(IDENTITY, 1, "0 * * * * * *", b"payload", &options);
        let right = derive_schedule_id_parts(IDENTITY, 1, "0 * * * * * *", b"payload", &options);
        assert_eq!(left, right);
    }

    #[test]
    fn different_payload_derives_a_different_id() {
        let options = TaskOptions::default();
        let left = derive_schedule_id_parts(IDENTITY, 1, "0 * * * * * *", b"payload-a", &options);
        let right = derive_schedule_id_parts(IDENTITY, 1, "0 * * * * * *", b"payload-b", &options);
        assert_ne!(left, right);
    }

    #[test]
    fn different_declaration_version_derives_a_different_id() {
        let options = TaskOptions::default();
        let left = derive_schedule_id_parts(IDENTITY, 1, "0 * * * * * *", b"payload", &options);
        let right = derive_schedule_id_parts(IDENTITY, 2, "0 * * * * * *", b"payload", &options);
        assert_ne!(left, right);
    }
}
