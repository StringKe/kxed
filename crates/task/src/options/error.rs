use std::fmt::{Display, Formatter};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TaskOptionsError {
    InvalidResultLimit,
    InvalidRetryAttempts,
    RetryBackoffTooLarge,
    InvalidAttemptTimeout,
    InvalidExecutionTimeout,
    ConflictingDeadlines,
    CronAbsoluteDeadline,
    CronLinkedCancellation,
    TooManyRetryableFailures,
    EmptyRetryableFailures,
    RetryRequiresIdempotency,
    EmptyIdempotencyKey,
    IdempotencyKeyTooLong,
    InvalidAffinityNamespace,
    EmptyAffinityKey,
    AffinityKeyTooLong,
    AffinityKeyNotUtf8,
    DeadlineNotFuture,
    DeadlineBeforeTrigger,
    ResultLimitExceedsSpec { declared: usize, limit: usize },
}

impl Display for TaskOptionsError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::ResultLimitExceedsSpec { declared, limit } => write!(
                formatter,
                "Task result declaration {declared} exceeds schema limit {limit}"
            ),
            error => formatter.write_str(match error {
                Self::InvalidResultLimit => {
                    "max encoded Task result bytes must be positive and bounded"
                }
                Self::InvalidRetryAttempts => {
                    "Task retry attempts must be within the supported bound"
                }
                Self::RetryBackoffTooLarge => "Task retry backoff exceeds the supported bound",
                Self::InvalidAttemptTimeout => "Task attempt timeout must be positive and bounded",
                Self::InvalidExecutionTimeout => {
                    "Task execution timeout must be positive and bounded"
                }
                Self::ConflictingDeadlines => {
                    "Task absolute deadline and execution timeout are mutually exclusive"
                }
                Self::CronAbsoluteDeadline => "Cron schedule does not accept an absolute deadline",
                Self::CronLinkedCancellation => {
                    "Cron schedule cannot link a process cancellation token"
                }
                Self::TooManyRetryableFailures => "Task retryable failure set exceeds its bound",
                Self::EmptyRetryableFailures => "retrying Task requires a retryable failure set",
                Self::RetryRequiresIdempotency => "Task retry requires an idempotency key",
                Self::EmptyIdempotencyKey => "Task idempotency key must not be empty",
                Self::IdempotencyKeyTooLong => "Task idempotency key exceeds its byte limit",
                Self::InvalidAffinityNamespace => {
                    "Task affinity namespace must be non-empty bounded ASCII"
                }
                Self::EmptyAffinityKey => "Task affinity key must not be empty",
                Self::AffinityKeyTooLong => "Task affinity key exceeds its byte limit",
                Self::AffinityKeyNotUtf8 => "Task affinity key must be valid UTF-8",
                Self::DeadlineNotFuture => "Task deadline must be in the future",
                Self::DeadlineBeforeTrigger => "Task deadline is not after its trigger",
                Self::ResultLimitExceedsSpec { .. } => unreachable!(),
            }),
        }
    }
}

impl std::error::Error for TaskOptionsError {}
