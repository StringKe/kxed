use crate::CancellationToken;
use crate::TaskAffinity;
use crate::TaskSpec;
use std::time::{Duration, SystemTime};

mod cron_identity;
#[cfg(test)]
mod declared_retry_tests;
mod error;
mod idempotency_key;
mod priority;
mod retry;
#[cfg(test)]
mod retry_delay_tests;

pub use error::TaskOptionsError;
pub use idempotency_key::IdempotencyKey;
pub use priority::TaskPriority;
pub use retry::{RetryPolicy, RetryableFailure};

pub const MAX_RETRY_ATTEMPTS: u32 = 16;
pub const MAX_RETRY_BACKOFF: Duration = Duration::from_secs(60 * 60);
pub const MAX_ATTEMPT_TIMEOUT: Duration = Duration::from_secs(24 * 60 * 60);
pub const MAX_EXECUTION_TIMEOUT: Duration = Duration::from_secs(24 * 60 * 60);
pub const MAX_IDEMPOTENCY_KEY_BYTES: usize = 256;
pub const MIN_ENCODED_RESULT_BYTES: usize = 64;
/// `#[task]` 省略 `max_input` 时的输入编码上限。
pub const DEFAULT_TASK_INPUT_BYTES: usize = 16 * 1024;
/// `#[task]` 省略 `max_result` 时的结果编码上限。
pub const DEFAULT_TASK_RESULT_BYTES: usize = 16 * 1024;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TaskOptions {
    deadline: Option<SystemTime>,
    execution_timeout: Option<Duration>,
    /// `None` 表示跟随 `TaskSpec::RETRY`，提交入口解析成具体值。
    retry: Option<RetryPolicy>,
    idempotency_key: Option<IdempotencyKey>,
    cancellation: Option<CancellationToken>,
    affinity: Option<TaskAffinity>,
    /// `None` 表示跟随 `TaskSpec::MAX_ENCODED_RESULT_BYTES`，提交入口解析成具体值。
    max_encoded_result_bytes: Option<usize>,
    /// `None` 表示跟随 `TaskSpec::PRIORITY`，提交入口解析成具体值。
    priority: Option<TaskPriority>,
}

impl TaskOptions {
    /// 把这次提交的结果编码上限收得比声明的 `max_result` 更紧；上限覆盖 terminal ledger envelope，
    /// 避免完成后突破 admission 预留。低于 64 或高于声明值在 `validate` 与提交时报错，与 `with_timeout` 同形。
    pub fn with_max_result(mut self, bytes: usize) -> Self {
        self.max_encoded_result_bytes = Some(bytes);
        self
    }

    pub fn with_deadline(mut self, deadline: SystemTime) -> Self {
        self.deadline = Some(deadline);
        self
    }

    /// 越界值在 `validate` 与提交时以 `InvalidExecutionTimeout` 报出，与 `with_deadline` 同形。
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.execution_timeout = Some(timeout);
        self
    }

    /// 覆盖声明的默认重试策略，传 `RetryPolicy::none()` 关闭重试。
    pub fn with_retry(mut self, retry: RetryPolicy) -> Self {
        self.retry = Some(retry);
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

    /// 覆盖声明的默认优先级；不进入幂等指纹，同键重提沿用第一次接纳的优先级。
    pub fn with_priority(mut self, priority: TaskPriority) -> Self {
        self.priority = Some(priority);
        self
    }

    /// `None` 表示跟随 Task 声明的优先级。
    pub const fn priority(&self) -> Option<TaskPriority> {
        self.priority
    }

    pub const fn deadline(&self) -> Option<SystemTime> {
        self.deadline
    }

    pub const fn timeout(&self) -> Option<Duration> {
        self.execution_timeout
    }

    /// 提交入口解析前，没有 `with_retry` 时读作 `RetryPolicy::none()`。
    pub const fn retry(&self) -> RetryPolicy {
        match self.retry {
            Some(retry) => retry,
            None => RetryPolicy::none(),
        }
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

    /// `None` 表示跟随 Task 声明的结果上限。
    pub const fn max_encoded_result_bytes(&self) -> Option<usize> {
        self.max_encoded_result_bytes
    }

    /// 提交入口已经 `resolve_for` 过；未解析时取下限，只会让结果更早判为超限，不会突破预留。
    pub(crate) fn result_limit(&self) -> usize {
        self.max_encoded_result_bytes
            .unwrap_or(MIN_ENCODED_RESULT_BYTES)
    }

    /// 把「跟随声明」解析成具体上限，并核对显式值不超过声明。
    pub(crate) fn resolve_for<T: TaskSpec>(mut self) -> Result<Self, TaskOptionsError> {
        let limit = match self.max_encoded_result_bytes {
            None => T::MAX_ENCODED_RESULT_BYTES,
            Some(declared) if declared > T::MAX_ENCODED_RESULT_BYTES => {
                return Err(TaskOptionsError::ResultLimitExceedsSpec {
                    declared,
                    limit: T::MAX_ENCODED_RESULT_BYTES,
                })
            }
            Some(declared) => declared,
        };
        if !result_limit_in_bounds(limit) {
            return Err(TaskOptionsError::InvalidResultLimit);
        }
        self.max_encoded_result_bytes = Some(limit);
        self.priority.get_or_insert(T::PRIORITY);
        self.retry.get_or_insert(T::RETRY);
        Ok(self)
    }

    pub fn validate(&self) -> Result<(), TaskOptionsError> {
        self.validate_inner(true)
    }

    fn validate_inner(&self, require_idempotency: bool) -> Result<(), TaskOptionsError> {
        if self
            .max_encoded_result_bytes
            .is_some_and(|limit| !result_limit_in_bounds(limit))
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
        let retry = self.retry();
        if !(1..=MAX_RETRY_ATTEMPTS).contains(&retry.max_attempts) {
            return Err(TaskOptionsError::InvalidRetryAttempts);
        }
        if retry.backoff > MAX_RETRY_BACKOFF {
            return Err(TaskOptionsError::RetryBackoffTooLarge);
        }
        if retry
            .attempt_timeout
            .is_some_and(|timeout| timeout.is_zero() || timeout > MAX_ATTEMPT_TIMEOUT)
        {
            return Err(TaskOptionsError::InvalidAttemptTimeout);
        }
        if retry.retryable & !retry::VALID_BITS != 0 {
            return Err(TaskOptionsError::TooManyRetryableFailures);
        }
        if retry.max_attempts > 1 && retry.failure_bits() == 0 {
            return Err(TaskOptionsError::EmptyRetryableFailures);
        }
        if require_idempotency
            && retry.max_attempts > 1
            && retry.may_rerun_side_effects()
            && self.idempotency_key.is_none()
        {
            return Err(TaskOptionsError::RetryRequiresIdempotency);
        }
        Ok(())
    }

    pub fn validate_for<T: TaskSpec>(&self) -> Result<(), TaskOptionsError> {
        self.clone().resolve_for::<T>()?.validate()
    }

    /// wire 上重建的 cron options：结果上限已经按接收侧注册表核对过，
    /// 这里只补齐与 `validate_cron_for` 相同的其余 cron 约束。
    pub(crate) fn validate_cron_wire(&self) -> Result<(), TaskOptionsError> {
        self.validate_inner(false)?;
        self.validate_cron_shape()
    }

    /// 返回解析过结果上限的 options，cron 身份与模板都以解析后的值为准。
    pub(crate) fn validate_cron_for<T: TaskSpec>(&self) -> Result<Self, TaskOptionsError> {
        let resolved = self.clone().resolve_for::<T>()?;
        resolved.validate_inner(false)?;
        resolved.validate_cron_shape()?;
        if resolved.priority != Some(T::PRIORITY) {
            return Err(TaskOptionsError::CronPriority);
        }
        Ok(resolved)
    }

    fn validate_cron_shape(&self) -> Result<(), TaskOptionsError> {
        if self.deadline.is_some() {
            return Err(TaskOptionsError::CronAbsoluteDeadline);
        }
        if self.cancellation.is_some() {
            return Err(TaskOptionsError::CronLinkedCancellation);
        }
        Ok(())
    }
}

fn result_limit_in_bounds(limit: usize) -> bool {
    (MIN_ENCODED_RESULT_BYTES..=u32::MAX as usize).contains(&limit)
}
