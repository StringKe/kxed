use super::TaskOptions;

/// `derive_schedule_id` 把这份 digest 拼进 `CronScheduleId`，必须覆盖 cron 路径上全部会改变执行行为的字段。
/// `deadline` 与 `cancellation` 不参与：`validate_cron_for` 已拒绝 cron 携带两者。
const CRON_OPTIONS_DIGEST_DOMAIN: &str = "kxed.task.cron.schedule-id.options.v2";

impl TaskOptions {
    /// 同 payload、不同 `retry` / `timeout` / `idempotency_key` / `affinity` / 结果上限的两条计划
    /// 必须落到不同的 `CronScheduleId`，否则后一次的 options 会被幂等命中静默丢弃。
    pub(crate) fn cron_identity_digest(&self) -> blake3::Hash {
        let mut hasher = blake3::Hasher::new_derive_key(CRON_OPTIONS_DIGEST_DOMAIN);
        match self.idempotency_key() {
            Some(key) => {
                hasher.update(&[1]);
                let bytes = key.as_str().as_bytes();
                hasher.update(&(bytes.len() as u64).to_be_bytes());
                hasher.update(bytes);
            }
            None => {
                hasher.update(&[0]);
            }
        }
        let retry = self.retry();
        hasher.update(&retry.max_attempts().to_be_bytes());
        hasher.update(&retry.backoff().as_nanos().to_be_bytes());
        optional_nanos(&mut hasher, retry.attempt_timeout());
        hasher.update(&[retry.flags()]);
        optional_nanos(&mut hasher, self.timeout());
        hasher.update(&(self.result_limit() as u64).to_be_bytes());
        match self.affinity() {
            Some(affinity) => {
                hasher.update(&[1]);
                hasher.update(&(affinity.namespace().len() as u64).to_be_bytes());
                hasher.update(affinity.namespace().as_bytes());
                hasher.update(&(affinity.key().len() as u64).to_be_bytes());
                hasher.update(affinity.key());
            }
            None => {
                hasher.update(&[0]);
            }
        }
        hasher.finalize()
    }
}

fn optional_nanos(hasher: &mut blake3::Hasher, value: Option<std::time::Duration>) {
    match value {
        Some(value) => {
            hasher.update(&[1]);
            hasher.update(&value.as_nanos().to_be_bytes());
        }
        None => {
            hasher.update(&[0]);
        }
    }
}
