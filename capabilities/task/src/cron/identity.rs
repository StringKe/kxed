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

/// 带非缺省 misfire 或 overlap 的未命名计划：策略不同就是另一条计划，缺省策略的 id 与之前的版本相同。
pub(crate) fn derive_policy_schedule_id(
    content: CronScheduleId,
    policy: [u8; 2],
) -> CronScheduleId {
    let mut hasher = blake3::Hasher::new_derive_key("kxed.task.cron.schedule-id.policy.v1");
    hasher.update(content.as_bytes());
    hasher.update(&policy);
    let digest = hasher.finalize();
    let mut bytes = [0_u8; 16];
    bytes.copy_from_slice(&digest.as_bytes()[..16]);
    CronScheduleId::from_bytes(bytes)
}

/// `declare_cron` 的计划按名字对账：id 与内容无关，改表达式、payload 或 options 时落到同一个 id 上原子替换。
pub(crate) fn derive_named_schedule_id(identity: &str, version: u32, name: &str) -> CronScheduleId {
    let mut hasher = blake3::Hasher::new_derive_key("kxed.task.cron.schedule-id.named.v1");
    hasher.update(&(identity.len() as u64).to_be_bytes());
    hasher.update(identity.as_bytes());
    hasher.update(&version.to_be_bytes());
    hasher.update(&(name.len() as u64).to_be_bytes());
    hasher.update(name.as_bytes());
    let digest = hasher.finalize();
    let mut bytes = [0_u8; 16];
    bytes.copy_from_slice(&digest.as_bytes()[..16]);
    CronScheduleId::from_bytes(bytes)
}

/// 显式内存模式的命名计划：宣告与重宣告都假定同一个 id 的内容不变，id 因此同时取内容与名字，同名不同内容由 `declared` 新者胜出。
pub(crate) fn derive_labelled_schedule_id(content: CronScheduleId, name: &str) -> CronScheduleId {
    let mut hasher = blake3::Hasher::new_derive_key("kxed.task.cron.schedule-id.labelled.v1");
    hasher.update(content.as_bytes());
    hasher.update(&(name.len() as u64).to_be_bytes());
    hasher.update(name.as_bytes());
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
    use super::{derive_labelled_schedule_id, derive_named_schedule_id, derive_schedule_id_parts};
    use crate::TaskOptions;

    const IDENTITY: &str = "test.cron-identity.probe";

    #[test]
    fn a_labelled_id_depends_on_both_content_and_name() {
        let options = TaskOptions::default();
        let content = derive_schedule_id_parts(IDENTITY, 1, "0 * * * * * *", b"", &options);
        let other = derive_schedule_id_parts(IDENTITY, 1, "0 0 * * * * *", b"", &options);
        let nightly = derive_labelled_schedule_id(content, "nightly");
        assert_eq!(nightly, derive_labelled_schedule_id(content, "nightly"));
        assert_ne!(nightly, derive_labelled_schedule_id(content, "hourly"));
        assert_ne!(nightly, derive_labelled_schedule_id(other, "nightly"));
        assert_ne!(nightly, content);
    }

    #[test]
    fn a_named_id_depends_only_on_identity_version_and_name() {
        let named = derive_named_schedule_id(IDENTITY, 1, "nightly");
        assert_eq!(named, derive_named_schedule_id(IDENTITY, 1, "nightly"));
        assert_ne!(named, derive_named_schedule_id(IDENTITY, 2, "nightly"));
        assert_ne!(named, derive_named_schedule_id(IDENTITY, 1, "hourly"));
        let content =
            derive_schedule_id_parts(IDENTITY, 1, "0 * * * * * *", b"", &TaskOptions::default());
        assert_ne!(named, content);
    }

    #[test]
    fn different_declaration_version_derives_a_different_id() {
        let options = TaskOptions::default();
        let left = derive_schedule_id_parts(IDENTITY, 1, "0 * * * * * *", b"payload", &options);
        let right = derive_schedule_id_parts(IDENTITY, 2, "0 * * * * * *", b"payload", &options);
        assert_ne!(left, right);
    }
}
