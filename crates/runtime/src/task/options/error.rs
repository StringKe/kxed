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
    #[error("Task retry policy carries unknown flags")]
    InvalidRetryPolicy,
    #[error("Task execution timeout must be positive and bounded")]
    InvalidExecutionTimeout,
    #[error(
        "Task absolute deadline and execution timeout are mutually exclusive; keep only .deadline(..) or .timeout(..)"
    )]
    ConflictingDeadlines,
    #[error("Cron schedule does not accept an absolute deadline")]
    CronAbsoluteDeadline,
    #[error("Cron schedule cannot link a process cancellation token")]
    CronLinkedCancellation,
    #[error(
        "Task submitted inside an external transaction cannot link a process cancellation token; remove .cancellation(..) or drop .within(..)"
    )]
    TransactionLinkedCancellation,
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
    #[error(
        "Task result limit {declared} exceeds the declared max_result {limit}; .max_result(..) can only tighten it"
    )]
    ResultLimitExceedsSpec { declared: usize, limit: usize },
    #[error("Task exclusive key must be 1..=128 visible ASCII bytes without whitespace")]
    InvalidExclusiveKey,
    #[error(
        "Task exclusive keys need Task storage: the explicit in-memory mode cannot see Tasks running in other processes; remove .exclusive(..) and #[task(exclusive = ..)] or configure tasks.storage.url"
    )]
    ExclusiveNeedsStorage,
    #[error(
        "Task .then(..) and .catch(..) need Task storage: the follower is admitted together with the settlement of the previous Task; remove them or configure tasks.storage.url"
    )]
    ChainNeedsStorage,
    #[error("Task unique key must be 1..=256 bytes")]
    InvalidUniqueKey,
    #[error("Task unique period must be whole milliseconds within 1ms..=365d")]
    InvalidUniquePeriod,
    #[error(
        "Task unique period and on_conflict apply to a unique key; write #[task(unique = ..)] or .unique(..) as well"
    )]
    UniqueTermsWithoutKey,
    #[error(
        "Task unique keys need Task storage: the explicit in-memory mode cannot see Tasks admitted by other processes; remove .unique(..) and #[task(unique = ..)] or configure tasks.storage.url"
    )]
    UniqueNeedsStorage,
    #[error(
        "Task .unique(..) cannot be combined with .cancellation(..): a duplicate submission returns the existing Task, which the token must not cancel; remove one of them"
    )]
    UniqueLinkedCancellation,
}
