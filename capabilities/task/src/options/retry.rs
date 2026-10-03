use super::{TaskOptionsError, MAX_RETRY_ATTEMPTS, MAX_RETRY_BACKOFF};
use crate::TaskId;
use std::time::Duration;

/// `retryable` 字节的最高位标记指数退避：序列化布局不变，旧记录解出来仍是固定间隔。
const EXPONENTIAL: u8 = 0x80;
const FAILURE_BITS: u8 = 0x3f;
pub(super) const VALID_BITS: u8 = FAILURE_BITS | EXPONENTIAL;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct RetryPolicy {
    pub(super) max_attempts: u32,
    pub(super) backoff: Duration,
    pub(super) attempt_timeout: Option<Duration>,
    pub(super) retryable: u8,
}

impl RetryPolicy {
    pub const fn none() -> Self {
        Self {
            max_attempts: 1,
            backoff: Duration::ZERO,
            attempt_timeout: None,
            retryable: 0,
        }
    }

    /// 默认只重试确定没有运行过 handler 的 attempt；可能已经产生副作用的失败类别
    /// 必须经 `with_retryable_failures` 显式选入。
    pub fn fixed(max_attempts: u32, backoff: Duration) -> Result<Self, TaskOptionsError> {
        if !(1..=MAX_RETRY_ATTEMPTS).contains(&max_attempts) {
            return Err(TaskOptionsError::InvalidRetryAttempts);
        }
        if backoff > MAX_RETRY_BACKOFF {
            return Err(TaskOptionsError::RetryBackoffTooLarge);
        }
        Ok(Self {
            max_attempts,
            backoff,
            attempt_timeout: None,
            retryable: RetryableFailure::NotExecuted.bit(),
        })
    }

    /// 第 n 次重试前等待 `initial × 2^(n-1)`，封顶 `MAX_RETRY_BACKOFF`，再叠加与 `fixed` 相同的抖动。
    pub fn exponential(max_attempts: u32, initial: Duration) -> Result<Self, TaskOptionsError> {
        let mut policy = Self::fixed(max_attempts, initial)?;
        policy.retryable |= EXPONENTIAL;
        Ok(policy)
    }

    pub fn with_attempt_timeout(mut self, timeout: Duration) -> Result<Self, TaskOptionsError> {
        if timeout.is_zero() || timeout > super::MAX_ATTEMPT_TIMEOUT {
            return Err(TaskOptionsError::InvalidAttemptTimeout);
        }
        self.attempt_timeout = Some(timeout);
        Ok(self)
    }

    pub const fn max_attempts(self) -> u32 {
        self.max_attempts
    }

    pub const fn backoff(self) -> Duration {
        self.backoff
    }

    pub const fn is_exponential(self) -> bool {
        self.retryable & EXPONENTIAL != 0
    }

    /// 第 `attempt` 次尝试前的实际等待：在基础退避之上叠加最多 25% 的抖动，只延后不提前。
    /// 熵源是 `TaskId` 与 `attempt`，同批失败的任务不会在同一刻重试，同一任务的节奏仍可复现。
    pub fn delay(self, id: TaskId, attempt: u32) -> Duration {
        let base = self.base_delay(attempt);
        if base.is_zero() {
            return Duration::ZERO;
        }
        let mut hasher = blake3::Hasher::new_derive_key("kxed.task.retry.jitter.v1");
        hasher.update(id.as_bytes());
        hasher.update(&attempt.to_be_bytes());
        let digest = hasher.finalize();
        let word = u64::from_be_bytes(digest.as_bytes()[..8].try_into().expect("8 bytes"));
        base + (base / 4).mul_f64(word as f64 / u64::MAX as f64)
    }

    fn base_delay(self, attempt: u32) -> Duration {
        if !self.is_exponential() {
            return self.backoff;
        }
        let shift = attempt.saturating_sub(1).min(63);
        let factor = 1u64 << shift;
        let nanos = self.backoff.as_nanos().saturating_mul(u128::from(factor));
        let cap = MAX_RETRY_BACKOFF.as_nanos();
        Duration::from_nanos(nanos.min(cap) as u64)
    }

    pub const fn attempt_timeout(self) -> Option<Duration> {
        self.attempt_timeout
    }

    pub fn with_retryable_failures(
        mut self,
        failures: &[RetryableFailure],
    ) -> Result<Self, TaskOptionsError> {
        if failures.len() > RetryableFailure::COUNT {
            return Err(TaskOptionsError::TooManyRetryableFailures);
        }
        let set = failures.iter().fold(0, |set, failure| set | failure.bit());
        self.retryable = (self.retryable & EXPONENTIAL) | set;
        if self.max_attempts > 1 && set == 0 {
            return Err(TaskOptionsError::EmptyRetryableFailures);
        }
        Ok(self)
    }

    pub const fn retries(self, failure: RetryableFailure) -> bool {
        self.retryable & failure.bit() != 0
    }

    pub(super) const fn failure_bits(self) -> u8 {
        self.retryable & FAILURE_BITS
    }

    /// 选入的类别里有没有 handler 可能已经运行过的失败：只有这时重试才需要幂等键。
    pub(super) const fn may_rerun_side_effects(self) -> bool {
        self.failure_bits() & !RetryableFailure::NotExecuted.bit() != 0
    }

    /// cron 身份只在新增位非零时追加一个字节，已有 schedule 的 id 因此不变。
    pub(super) const fn extended_bits(self) -> u8 {
        self.retryable
            & (RetryableFailure::NotExecuted.bit()
                | RetryableFailure::Indeterminate.bit()
                | EXPONENTIAL)
    }
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self::none()
    }
}

/// 一次 attempt 失败后可以选入重试的类别。
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum RetryableFailure {
    /// handler 返回了 `Err(E)`；`NormalTask::is_retryable` 返回 false 的错误不重试。
    Business,
    /// 本机 attempt 期限到期，handler 可能已经产生副作用。
    AttemptTimeout,
    Panic,
    Codec,
    /// handler 确定没有运行：亲和目标拒绝、停机或请求未送达。
    NotExecuted,
    /// 请求已经交出但结果未知，handler 可能已经运行。
    Indeterminate,
}

impl RetryableFailure {
    const COUNT: usize = 6;

    pub(super) const fn bit(self) -> u8 {
        match self {
            Self::Business => 1,
            Self::AttemptTimeout => 2,
            Self::Panic => 4,
            Self::Codec => 8,
            Self::NotExecuted => 16,
            Self::Indeterminate => 32,
        }
    }
}
