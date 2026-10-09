#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum TaskOptionsError {
    #[error("max encoded Task result bytes must be positive and bounded")]
    InvalidResultLimit,
    #[error("Task retry attempts must be within the supported bound")]
    InvalidRetryAttempts,
    #[error("Task retry backoff exceeds the supported bound")]
    RetryBackoffTooLarge,
    #[error("Task attempt timeout must be positive and bounded")]
    InvalidAttemptTimeout,
    #[error("Task execution timeout must be positive and bounded")]
    InvalidExecutionTimeout,
    #[error("Task absolute deadline and execution timeout are mutually exclusive")]
    ConflictingDeadlines,
    #[error("Cron schedule does not accept an absolute deadline")]
    CronAbsoluteDeadline,
    #[error("Cron schedule cannot link a process cancellation token")]
    CronLinkedCancellation,
    #[error("Cron occurrences use the Task declaration priority; remove with_priority or change the declaration")]
    CronPriority,
    #[error(
        "Task submitted inside an external transaction cannot link a process cancellation token"
    )]
    TransactionLinkedCancellation,
    #[error("Task retryable failure set exceeds its bound")]
    TooManyRetryableFailures,
    #[error("retrying Task requires a retryable failure set")]
    EmptyRetryableFailures,
    #[error("Task retry (declared with #[task(retry = ..)] or set with TaskOptions::with_retry) may rerun a handler that already ran; add TaskOptions::with_idempotency_key")]
    RetryRequiresIdempotency,
    #[error("Task idempotency key must not be empty")]
    EmptyIdempotencyKey,
    #[error("Task idempotency key exceeds its byte limit")]
    IdempotencyKeyTooLong,
    #[error("Task affinity namespace must be non-empty bounded ASCII")]
    InvalidAffinityNamespace,
    #[error("Task affinity key must not be empty")]
    EmptyAffinityKey,
    #[error("Task affinity key exceeds its byte limit")]
    AffinityKeyTooLong,
    #[error("Task affinity key must be valid UTF-8")]
    AffinityKeyNotUtf8,
    #[error("Task deadline must be in the future")]
    DeadlineNotFuture,
    #[error("Task deadline is not after its trigger")]
    DeadlineBeforeTrigger,
    #[error("Task result declaration {declared} exceeds schema limit {limit}")]
    ResultLimitExceedsSpec { declared: usize, limit: usize },
}
