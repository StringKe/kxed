use super::{RetryableFailure, TaskOptions};

/// `derive_schedule_id` 把这份 digest 拼进 `CronScheduleId`，必须覆盖 cron 路径上
/// 全部可自定义、会改变执行行为的 `TaskOptions` 字段。`deadline` 与 `cancellation`
/// 不参与：`validate_cron_for` 已拒绝 cron 携带两者，纳入与否不影响可区分性。
const CRON_OPTIONS_DIGEST_DOMAIN: &str = "kxed.task.cron.schedule-id.options.v1";

impl TaskOptions {
    /// 同 payload、不同 `retry` / `timeout` / `idempotency_key` / `affinity` / 结果上限的两次
    /// `schedule_cron` 必须落到不同的 `CronScheduleId`，否则后一次调用的 options
    /// 会被幂等命中静默丢弃。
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
        match retry.attempt_timeout() {
            Some(timeout) => {
                hasher.update(&[1]);
                hasher.update(&timeout.as_nanos().to_be_bytes());
            }
            None => {
                hasher.update(&[0]);
            }
        }
        hasher.update(&[
            retry.retries(RetryableFailure::Business) as u8,
            retry.retries(RetryableFailure::AttemptTimeout) as u8,
            retry.retries(RetryableFailure::Panic) as u8,
            retry.retries(RetryableFailure::Codec) as u8,
        ]);
        match self.timeout() {
            Some(timeout) => {
                hasher.update(&[1]);
                hasher.update(&timeout.as_nanos().to_be_bytes());
            }
            None => {
                hasher.update(&[0]);
            }
        }
        hasher.update(&(self.result_limit() as u64).to_be_bytes());
        // 与 affinity 同理：只用旧四类与固定间隔的 schedule 一个字节都不追加，id 保持不变。
        let extended = retry.extended_bits();
        if extended != 0 {
            hasher.update(&[extended]);
        }
        // affinity 改变 occurrence 的落点，两条只差 affinity 的 schedule 必须是
        // 两个 id。没有声明时一个字节都不追加：未用亲和的 schedule 因此与引入
        // 亲和之前派生出同一个 id，滚动升级期不会把同一条 schedule 裂成两条。
        if let Some(affinity) = self.affinity() {
            hasher.update(&(affinity.namespace().len() as u64).to_be_bytes());
            hasher.update(affinity.namespace().as_bytes());
            hasher.update(&(affinity.key().len() as u64).to_be_bytes());
            hasher.update(affinity.key());
        }
        hasher.finalize()
    }
}
