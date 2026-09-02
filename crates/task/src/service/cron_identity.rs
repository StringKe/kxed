use crate::cron::CronScheduleId;
use crate::{TaskOptions, TaskSpec};

/// `CronScheduleId` 必须是 `(T, normalized 表达式, payload, options)` 的纯函数：
/// 只有这样，N 个进程各自 `schedule_cron` 相同内容时才会算出同一个 id，
/// HRW owner 判定与幂等去重才有意义。旧实现用进程内单调 id，天然跨进程分叉。
pub(crate) fn derive_schedule_id<T: TaskSpec>(
    normalized: &str,
    payload: &[u8],
    options: &TaskOptions,
) -> CronScheduleId {
    let mut hasher = blake3::Hasher::new_derive_key("kxed.task.cron.schedule-id.v1");
    hasher.update(&(T::IDENTITY.len() as u64).to_be_bytes());
    hasher.update(T::IDENTITY.as_bytes());
    hasher.update(&T::VERSION.to_be_bytes());
    hasher.update(&(normalized.len() as u64).to_be_bytes());
    hasher.update(normalized.as_bytes());
    hasher.update(blake3::hash(payload).as_bytes());
    hasher.update(options.cron_identity_digest().as_bytes());
    let digest = hasher.finalize();
    let mut bytes = [0_u8; 16];
    bytes.copy_from_slice(&digest.as_bytes()[..16]);
    CronScheduleId::from_bytes(bytes)
}

#[cfg(test)]
mod tests {
    use super::derive_schedule_id;
    use crate::{TaskMode, TaskOptions, TaskSpec};
    use serde::{Deserialize, Serialize};

    #[derive(Serialize, Deserialize)]
    struct Probe;

    impl TaskSpec for Probe {
        type Output = ();
        type Error = ();

        const KIND: u16 = 9000;
        const IDENTITY: &'static str = "test.cron-identity.probe";
        const VERSION: u32 = 1;
        const MODE: TaskMode = TaskMode::Normal;
        const MAX_ENCODED_INPUT_BYTES: usize = 64;
        const MAX_ENCODED_RESULT_BYTES: usize = 64;
    }

    #[test]
    fn same_inputs_derive_the_same_id() {
        let options = TaskOptions::default();
        let left = derive_schedule_id::<Probe>("0 * * * * * *", b"payload", &options);
        let right = derive_schedule_id::<Probe>("0 * * * * * *", b"payload", &options);
        assert_eq!(left, right);
    }

    #[test]
    fn different_payload_derives_a_different_id() {
        let options = TaskOptions::default();
        let left = derive_schedule_id::<Probe>("0 * * * * * *", b"payload-a", &options);
        let right = derive_schedule_id::<Probe>("0 * * * * * *", b"payload-b", &options);
        assert_ne!(left, right);
    }
}
