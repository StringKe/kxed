use crate::task::CancellationToken;
use crate::task::TaskAffinity;
use crate::task::TaskSpec;
use std::time::{Duration, SystemTime};

mod cron_digest;
mod error;
mod idempotency_key;
mod priority;
mod retry;
#[cfg(test)]
mod tests;

pub use error::TaskOptionsError;
pub use idempotency_key::IdempotencyKey;
pub use priority::TaskPriority;
pub use retry::RetryPolicy;

pub const MAX_RETRY_ATTEMPTS: u32 = 16;
pub const MAX_RETRY_BACKOFF: Duration = Duration::from_secs(60 * 60);
pub const MAX_ATTEMPT_TIMEOUT: Duration = Duration::from_secs(24 * 60 * 60);
pub const MAX_EXECUTION_TIMEOUT: Duration = Duration::from_secs(24 * 60 * 60);
pub const MAX_IDEMPOTENCY_KEY_BYTES: usize = 256;
pub const MIN_ENCODED_RESULT_BYTES: usize = 64;
/// `#[task]` 省略 `max_input` 时取协议上限，声明参数只用来收紧。
pub const DEFAULT_TASK_INPUT_BYTES: usize = crate::task::MAX_TASK_INPUT_BYTES;
/// `#[task]` 省略 `max_result` 时取协议上限，声明参数只用来收紧。
pub const DEFAULT_TASK_RESULT_BYTES: usize = crate::task::MAX_TASK_RESULT_BYTES;

/// 一次提交的选项；公开入口是 `Submit` builder，这里是它 `.await` 时交给 service 的内部形状。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct TaskOptions {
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
    /// 不进入幂等指纹，同键重提沿用第一次接纳的互斥键。
    exclusive: Option<crate::task::storage::Exclusive>,
    /// `.then` 与 `.catch` 编好的后继，不进入幂等指纹。
    followers: crate::task::durable::followers::Followers,
    /// 唯一键的业务部分与策略，不进入幂等指纹；接纳时与 Task 名字一起派生存储摘要。
    unique: Option<crate::task::storage::Unique>,
}

impl TaskOptions {
    /// 从 `TaskSpec` 实例统一生成声明的提交策略（互斥键与处置策略、唯一键与窗口/冲突处置）；
    /// 直接提交、批量提交、`then`/`catch` 后继落盘与定时计划均复用同一入口。
    pub(crate) fn declared_for<T: TaskSpec>(task: &T) -> Result<Self, TaskOptionsError> {
        let exclusive = task
            .exclusive_key()
            .map(|key| crate::task::storage::Exclusive::new(key, T::EXCLUSIVE_POLICY))
            .transpose()?;
        let unique = crate::task::submit::UniqueTerms::declared(task).build()?;
        Ok(Self::default()
            .with_exclusive(exclusive)
            .with_unique(unique))
    }

    pub(crate) fn with_unique(mut self, unique: Option<crate::task::storage::Unique>) -> Self {
        self.unique = unique;
        self
    }

    pub(crate) fn unique(&self) -> Option<&crate::task::storage::Unique> {
        self.unique.as_ref()
    }

    pub(crate) fn with_followers(
        mut self,
        followers: crate::task::durable::followers::Followers,
    ) -> Self {
        self.followers = followers;
        self
    }

    pub(crate) fn followers(&self) -> &crate::task::durable::followers::Followers {
        &self.followers
    }

    pub(crate) fn with_exclusive(
        mut self,
        exclusive: Option<crate::task::storage::Exclusive>,
    ) -> Self {
        self.exclusive = exclusive;
        self
    }

    pub(crate) fn exclusive(&self) -> Option<&crate::task::storage::Exclusive> {
        self.exclusive.as_ref()
    }

    /// 只能把结果上限收得比声明更紧；上限覆盖 terminal ledger envelope，避免完成后突破 admission 预留。
    pub(crate) fn with_max_result(mut self, bytes: usize) -> Self {
        self.max_encoded_result_bytes = Some(bytes);
        self
    }

    pub(crate) fn with_deadline(mut self, deadline: SystemTime) -> Self {
        self.deadline = Some(deadline);
        self
    }

    pub(crate) fn with_timeout(mut self, timeout: Duration) -> Self {
        self.execution_timeout = Some(timeout);
        self
    }

    pub(crate) fn with_retry(mut self, retry: RetryPolicy) -> Self {
        self.retry = Some(retry);
        self
    }

    pub(crate) fn with_idempotency_key(mut self, key: IdempotencyKey) -> Self {
        self.idempotency_key = Some(key);
        self
    }

    pub(crate) fn replace_idempotency_key(&mut self, key: IdempotencyKey) {
        self.idempotency_key = Some(key);
    }

    pub(crate) fn without_idempotency_key(mut self) -> Self {
        self.idempotency_key = None;
        self
    }

    /// 放置面 degraded 时框架退回普通执行路由，不会因为算不出目标就让整条链失败。
    pub(crate) fn with_affinity(mut self, affinity: TaskAffinity) -> Self {
        self.affinity = Some(affinity);
        self
    }

    pub(crate) fn with_cancellation(mut self, cancellation: CancellationToken) -> Self {
        self.cancellation = Some(cancellation);
        self
    }

    /// 不进入幂等指纹，同键重提沿用第一次接纳的优先级。
    pub(crate) fn with_priority(mut self, priority: TaskPriority) -> Self {
        self.priority = Some(priority);
        self
    }

    pub(crate) const fn priority(&self) -> Option<TaskPriority> {
        self.priority
    }

    pub(crate) const fn deadline(&self) -> Option<SystemTime> {
        self.deadline
    }

    pub(crate) const fn timeout(&self) -> Option<Duration> {
        self.execution_timeout
    }

    /// 提交入口解析前，没有 `with_retry` 时读作 `RetryPolicy::none()`。
    pub(crate) const fn retry(&self) -> RetryPolicy {
        match self.retry {
            Some(retry) => retry,
            None => RetryPolicy::none(),
        }
    }

    pub(crate) fn idempotency_key(&self) -> Option<&IdempotencyKey> {
        self.idempotency_key.as_ref()
    }

    pub(crate) fn cancellation(&self) -> Option<&CancellationToken> {
        self.cancellation.as_ref()
    }

    pub(crate) fn affinity(&self) -> Option<&TaskAffinity> {
        self.affinity.as_ref()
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
                });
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

    pub(crate) fn validate(&self) -> Result<(), TaskOptionsError> {
        if self
            .max_encoded_result_bytes
            .is_some_and(|limit| !result_limit_in_bounds(limit))
        {
            return Err(TaskOptionsError::InvalidResultLimit);
        }
        if self.deadline.is_some() && self.execution_timeout.is_some() {
            return Err(TaskOptionsError::ConflictingDeadlines);
        }
        if self.unique.is_some() && self.cancellation.is_some() {
            return Err(TaskOptionsError::UniqueLinkedCancellation);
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
        if retry.longest_backoff() > MAX_RETRY_BACKOFF {
            return Err(TaskOptionsError::RetryBackoffTooLarge);
        }
        if retry
            .attempt_timeout
            .is_some_and(|timeout| timeout.is_zero() || timeout > MAX_ATTEMPT_TIMEOUT)
        {
            return Err(TaskOptionsError::InvalidAttemptTimeout);
        }
        if !retry.valid_flags() {
            return Err(TaskOptionsError::InvalidRetryPolicy);
        }
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn validate_for<T: TaskSpec>(&self) -> Result<(), TaskOptionsError> {
        self.clone().resolve_for::<T>()?.validate()
    }

    /// wire 上重建的 cron options：结果上限已经按接收侧注册表核对过，这里只补齐其余 cron 约束。
    pub(crate) fn validate_cron_wire(&self) -> Result<(), TaskOptionsError> {
        self.validate()?;
        self.validate_cron_shape()
    }

    /// 返回解析过结果上限的 options，cron 身份与模板都以解析后的值为准。
    pub(crate) fn validate_cron_for<T: TaskSpec>(&self) -> Result<Self, TaskOptionsError> {
        let resolved = self.clone().resolve_for::<T>()?;
        resolved.validate()?;
        resolved.validate_cron_shape()?;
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
