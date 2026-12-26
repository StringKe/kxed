use super::TaskOptions;

/// `derive_schedule_id` 把这份 digest 拼进 `CronScheduleId`，必须覆盖 cron 路径上全部会改变执行行为的字段。
/// `deadline` 与 `cancellation` 不参与：`validate_cron_for` 已拒绝 cron 携带两者。
const CRON_OPTIONS_DIGEST_DOMAIN: &str = "kxed.task.cron.schedule-id.options.v2";

impl TaskOptions {
    /// 同 payload、不同 `retry` / `timeout` / `idempotency_key` / `affinity` / 结果上限的两条计划必须落到不同的 `CronScheduleId`，否则后一次的 options 会被幂等命中静默丢弃。
    pub(crate) fn cron_options_digest(&self) -> blake3::Hash {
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
        // 只有 `steps` 策略喂入退避表，其他策略的计划 id 与加入退避表之前相同。
        let steps = retry.step_table();
        if !steps.is_empty() {
            hasher.update(&[steps.len() as u8]);
        }
        for step in steps {
            hasher.update(&step.as_nanos().to_be_bytes());
        }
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
        // 仅在声明了互斥或唯一策略时喂入摘要，未声明时保持已有计划 ID 不变。
        if let Some(exclusive) = self.exclusive() {
            hasher.update(&[1]);
            hasher.update(&(exclusive.key().len() as u64).to_be_bytes());
            hasher.update(exclusive.key().as_bytes());
            hasher.update(&[u8::from(exclusive.skips())]);
        }
        if let Some(unique) = self.unique() {
            hasher.update(&[2]);
            hasher.update(&(unique.key().len() as u64).to_be_bytes());
            hasher.update(unique.key().as_bytes());
            hasher.update(&[u8::from(
                unique.policy() == crate::task::UniquePolicy::UntilStarted,
            )]);
            optional_nanos(&mut hasher, unique.period());
            hasher.update(&[u8::from(
                unique.conflict() == crate::task::UniqueConflict::Replace,
            )]);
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
