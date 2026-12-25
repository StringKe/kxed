use crate::task::TaskMode;

#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum TaskRegisterError {
    #[error("Task key {0} is already registered")]
    DuplicateKey(u64),
    #[error("Task name `{name}` is declared twice; give one of them #[task(name = \"..\")]")]
    DuplicateName { name: &'static str, version: u32 },
    #[error("Task key {key} declares incompatible mode {declared:?}")]
    ModeMismatch { key: u64, declared: TaskMode },
    #[error("Task child key {key} is not registered")]
    ChildNotRegistered { key: u64 },
    #[error("Task child key {key} has incompatible mode {declared:?}")]
    ChildModeMismatch { key: u64, declared: TaskMode },
    #[error("Task child key {key} has an incompatible schema")]
    ChildTypeMismatch { key: u64 },
    #[error("Task key {key} is reserved")]
    ReservedKey { key: u64 },
    #[error(
        "Task key {key} has an invalid name: it must be 1 to 256 ASCII bytes without whitespace"
    )]
    InvalidName { key: u64 },
    #[error("Task key {key} has an invalid schema version")]
    InvalidVersion { key: u64 },
    #[error(
        "Task `{name}` declares max_input = {declared}; it must be between 1 and {limit} bytes (MAX_TASK_INPUT_BYTES), so pass larger data by reference"
    )]
    InvalidInputLimit {
        name: &'static str,
        declared: usize,
        limit: usize,
    },
    #[error(
        "Task `{name}` declares max_result = {declared}; it must be between {min} and {limit} bytes (MAX_TASK_RESULT_BYTES), so return larger data by reference"
    )]
    InvalidResultLimit {
        name: &'static str,
        declared: usize,
        min: usize,
        limit: usize,
    },
    #[error(
        "Task key {key} exceeds the limit of {} registered declarations",
        crate::task::storage::MAX_STORE_DECLARATIONS
    )]
    TooManyDeclarations { key: u64 },
    #[error("Task key {key} declares dead_letter, which requires durable Task storage")]
    DeadLetterRequiresDurable { key: u64 },
    #[error(
        "Task key {key} declares dead_letter, which only applies to normal Tasks that are not graph children"
    )]
    DeadLetterNotNormal { key: u64 },
    #[error("Task key {key} declares a queue, which only applies to normal Tasks")]
    QueueNotNormal { key: u64 },
    #[error(
        "Task key {key} implements NormalTask::failed, which requires durable Task storage; configure tasks.storage.url or remove the failed hook"
    )]
    FailedHookRequiresDurable { key: u64 },
    #[error(
        "Task key {key} declares rate or global_concurrency, which requires durable Task storage; configure tasks.storage.url or remove them"
    )]
    LimitRequiresDurable { key: u64 },
    #[error(
        "Task key {key} declares unique, which requires durable Task storage; configure tasks.storage.url or remove unique"
    )]
    UniqueRequiresDurable { key: u64 },
    #[error(
        "Task key {key} declares exclusive, which requires durable Task storage; configure tasks.storage.url or remove exclusive"
    )]
    ExclusiveRequiresDurable { key: u64 },
    #[error(
        "Task key {key} declares an invalid limit: rate needs a count of at least 1 per whole-millisecond window of 1ms..=24h, global_concurrency must be 1..=1024, and both apply to normal Tasks only"
    )]
    InvalidLimit { key: u64 },
}
