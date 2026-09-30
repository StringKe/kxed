use crate::CancellationToken;
use crate::TaskAffinity;
use crate::TaskId;
use crate::TaskSpec;
use std::time::{Duration, SystemTime};

mod cron_identity;
mod error;
mod idempotency_key;
#[cfg(test)]
mod retry_delay_tests;

pub use error::TaskOptionsError;
pub use idempotency_key::IdempotencyKey;

pub const MAX_RETRY_ATTEMPTS: u32 = 16;
pub const MAX_RETRY_BACKOFF: Duration = Duration::from_secs(60 * 60);
pub const MAX_ATTEMPT_TIMEOUT: Duration = Duration::from_secs(24 * 60 * 60);
pub const MAX_EXECUTION_TIMEOUT: Duration = Duration::from_secs(24 * 60 * 60);
pub const MAX_IDEMPOTENCY_KEY_BYTES: usize = 256;
pub const MIN_ENCODED_RESULT_BYTES: usize = 64;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskOptions {
    deadline: Option<SystemTime>,
    execution_timeout: Option<Duration>,
    retry: RetryPolicy,
    idempotency_key: Option<IdempotencyKey>,
    cancellation: Option<CancellationToken>,
    affinity: Option<TaskAffinity>,
    max_encoded_result_bytes: usize,
}

impl TaskOptions {
    /// 声明值覆盖 terminal ledger envelope，避免完成后突破 admission 预留。
    pub fn new(max_encoded_result_bytes: usize) -> Result<Self, TaskOptionsError> {
        let options = Self {
            deadline: None,
            execution_timeout: None,
            retry: RetryPolicy::none(),
            idempotency_key: None,
            cancellation: None,
            affinity: None,
            max_encoded_result_bytes,
        };
        options.validate()?;
        Ok(options)
    }

    pub fn with_deadline(mut self, deadline: SystemTime) -> Self {
        self.deadline = Some(deadline);
        self
    }

    pub fn with_timeout(mut self, timeout: Duration) -> Result<Self, TaskOptionsError> {
        if timeout.is_zero() || timeout > MAX_EXECUTION_TIMEOUT {
            return Err(TaskOptionsError::InvalidExecutionTimeout);
        }
        self.execution_timeout = Some(timeout);
        Ok(self)
    }

    pub fn with_retry(mut self, retry: RetryPolicy) -> Self {
        self.retry = retry;
        self
    }

    pub fn with_idempotency_key(mut self, key: IdempotencyKey) -> Self {
        self.idempotency_key = Some(key);
        self
    }

    pub(crate) fn replace_idempotency_key(&mut self, key: IdempotencyKey) {
        self.idempotency_key = Some(key);
    }

    /// 声明这次 Task 与哪个实体同进程。放置面不可用时框架退化到本机执行，
    /// 不会因为算不出目标就让整条链失败。
    pub fn with_affinity(mut self, affinity: TaskAffinity) -> Self {
        self.affinity = Some(affinity);
        self
    }

    pub fn with_cancellation(mut self, cancellation: CancellationToken) -> Self {
        self.cancellation = Some(cancellation);
        self
    }

    pub const fn deadline(&self) -> Option<SystemTime> {
        self.deadline
    }

    pub const fn timeout(&self) -> Option<Duration> {
        self.execution_timeout
    }

    pub const fn retry(&self) -> RetryPolicy {
        self.retry
    }

    pub fn idempotency_key(&self) -> Option<&IdempotencyKey> {
        self.idempotency_key.as_ref()
    }

    pub fn cancellation(&self) -> Option<&CancellationToken> {
        self.cancellation.as_ref()
    }

    pub fn affinity(&self) -> Option<&TaskAffinity> {
        self.affinity.as_ref()
    }

    pub const fn max_encoded_result_bytes(&self) -> usize {
        self.max_encoded_result_bytes
    }

    pub fn validate(&self) -> Result<(), TaskOptionsError> {
        self.validate_inner(true)
    }

    fn validate_inner(&self, require_idempotency: bool) -> Result<(), TaskOptionsError> {
        if self.max_encoded_result_bytes < MIN_ENCODED_RESULT_BYTES
            || self.max_encoded_result_bytes > u32::MAX as usize
        {
            return Err(TaskOptionsError::InvalidResultLimit);
        }
        if self.deadline.is_some() && self.execution_timeout.is_some() {
            return Err(TaskOptionsError::ConflictingDeadlines);
        }
        if self
            .execution_timeout
            .is_some_and(|timeout| timeout.is_zero() || timeout > MAX_EXECUTION_TIMEOUT)
        {
            return Err(TaskOptionsError::InvalidExecutionTimeout);
        }
        if !(1..=MAX_RETRY_ATTEMPTS).contains(&self.retry.max_attempts) {
            return Err(TaskOptionsError::InvalidRetryAttempts);
        }
        if self.retry.backoff > MAX_RETRY_BACKOFF {
            return Err(TaskOptionsError::RetryBackoffTooLarge);
        }
        if self
            .retry
            .attempt_timeout
            .is_some_and(|timeout| timeout.is_zero() || timeout > MAX_ATTEMPT_TIMEOUT)
        {
            return Err(TaskOptionsError::InvalidAttemptTimeout);
        }
        if self.retry.retryable & !0x0f != 0 {
            return Err(TaskOptionsError::TooManyRetryableFailures);
        }
        if self.retry.max_attempts > 1 && self.retry.retryable == 0 {
            return Err(TaskOptionsError::EmptyRetryableFailures);
        }
        if require_idempotency && self.retry.max_attempts > 1 && self.idempotency_key.is_none() {
            return Err(TaskOptionsError::RetryRequiresIdempotency);
        }
        Ok(())
    }

    pub fn validate_for<T: TaskSpec>(&self) -> Result<(), TaskOptionsError> {
        self.validate()?;
        if self.max_encoded_result_bytes > T::MAX_ENCODED_RESULT_BYTES {
            return Err(TaskOptionsError::ResultLimitExceedsSpec {
                declared: self.max_encoded_result_bytes,
                limit: T::MAX_ENCODED_RESULT_BYTES,
            });
        }
        Ok(())
    }

    /// wire 上重建的 cron options：结果上限已经按接收侧注册表核对过，
    /// 这里只补齐与 `validate_cron_for` 相同的其余 cron 约束。
    pub(crate) fn validate_cron_wire(&self) -> Result<(), TaskOptionsError> {
        self.validate_inner(false)?;
        if self.deadline.is_some() {
            return Err(TaskOptionsError::CronAbsoluteDeadline);
        }
        if self.cancellation.is_some() {
            return Err(TaskOptionsError::CronLinkedCancellation);
        }
        Ok(())
    }

    pub(crate) fn validate_cron_for<T: TaskSpec>(&self) -> Result<(), TaskOptionsError> {
        self.validate_inner(false)?;
        if self.max_encoded_result_bytes > T::MAX_ENCODED_RESULT_BYTES {
            return Err(TaskOptionsError::ResultLimitExceedsSpec {
                declared: self.max_encoded_result_bytes,
                limit: T::MAX_ENCODED_RESULT_BYTES,
            });
        }
        if self.deadline.is_some() {
            return Err(TaskOptionsError::CronAbsoluteDeadline);
        }
        if self.cancellation.is_some() {
            return Err(TaskOptionsError::CronLinkedCancellation);
        }
        Ok(())
    }
}

impl Default for TaskOptions {
    fn default() -> Self {
        Self::new(MIN_ENCODED_RESULT_BYTES).expect("default Task result limit is valid")
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct RetryPolicy {
    max_attempts: u32,
    backoff: Duration,
    attempt_timeout: Option<Duration>,
    retryable: u8,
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
            retryable: RetryableFailure::Business.bit() | RetryableFailure::AttemptTimeout.bit(),
        })
    }

    pub fn with_attempt_timeout(mut self, timeout: Duration) -> Result<Self, TaskOptionsError> {
        if timeout.is_zero() || timeout > MAX_ATTEMPT_TIMEOUT {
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

    /// 第 `attempt` 次尝试前的实际等待：在 `backoff` 之上叠加最多 25% 的抖动，只延后不提前。
    /// 熵源是 `TaskId` 与 `attempt`，同批失败的任务不会在同一刻重试，同一任务的节奏仍可复现。
    pub fn delay(self, id: TaskId, attempt: u32) -> Duration {
        if self.backoff.is_zero() {
            return Duration::ZERO;
        }
        let mut hasher = blake3::Hasher::new_derive_key("kxed.task.retry.jitter.v1");
        hasher.update(id.as_bytes());
        hasher.update(&attempt.to_be_bytes());
        let digest = hasher.finalize();
        let word = u64::from_be_bytes(digest.as_bytes()[..8].try_into().expect("8 bytes"));
        self.backoff + (self.backoff / 4).mul_f64(word as f64 / u64::MAX as f64)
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
        self.retryable = failures.iter().fold(0, |set, failure| set | failure.bit());
        if self.max_attempts > 1 && self.retryable == 0 {
            return Err(TaskOptionsError::EmptyRetryableFailures);
        }
        Ok(self)
    }

    pub const fn retries(self, failure: RetryableFailure) -> bool {
        self.retryable & failure.bit() != 0
    }
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self::none()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum RetryableFailure {
    Business,
    AttemptTimeout,
    Panic,
    Codec,
}

impl RetryableFailure {
    const COUNT: usize = 4;

    const fn bit(self) -> u8 {
        match self {
            Self::Business => 1,
            Self::AttemptTimeout => 2,
            Self::Panic => 4,
            Self::Codec => 8,
        }
    }
}
