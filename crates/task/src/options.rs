use crate::CancellationToken;
use crate::TaskSpec;
use std::fmt::{Display, Formatter};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

mod cron_identity;
mod error;

pub use error::TaskOptionsError;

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

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct IdempotencyKey(Arc<str>);

impl IdempotencyKey {
    pub fn new(value: impl Into<Arc<str>>) -> Result<Self, TaskOptionsError> {
        let value = value.into();
        if value.is_empty() {
            return Err(TaskOptionsError::EmptyIdempotencyKey);
        }
        if value.len() > MAX_IDEMPOTENCY_KEY_BYTES {
            return Err(TaskOptionsError::IdempotencyKeyTooLong);
        }
        Ok(Self(value))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl serde::Serialize for IdempotencyKey {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        serializer.serialize_str(&self.0)
    }
}

impl<'de> serde::Deserialize<'de> for IdempotencyKey {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let value = <String as serde::Deserialize>::deserialize(deserializer)?;
        Self::new(value).map_err(serde::de::Error::custom)
    }
}

impl Display for IdempotencyKey {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}
