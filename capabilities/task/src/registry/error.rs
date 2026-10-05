use crate::TaskMode;

#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum TaskRegistrationError {
    #[error("Task kind {0} is already registered")]
    DuplicateKind(u16),
    #[error("Task identity {identity} version {version} is already registered")]
    DuplicateIdentity {
        identity: &'static str,
        version: u32,
    },
    #[error("Task kind {kind} declares incompatible mode {declared:?}")]
    ModeMismatch { kind: u16, declared: TaskMode },
    #[error("Task child kind {kind} is not registered")]
    ChildNotRegistered { kind: u16 },
    #[error("Task child kind {kind} has incompatible mode {declared:?}")]
    ChildModeMismatch { kind: u16, declared: TaskMode },
    #[error("Task child kind {kind} has an incompatible schema")]
    ChildTypeMismatch { kind: u16 },
    #[error("Task kind {kind} is reserved")]
    ReservedKind { kind: u16 },
    #[error("Task kind {kind} has an invalid identity")]
    InvalidIdentity { kind: u16 },
    #[error("Task kind {kind} has an invalid schema version")]
    InvalidVersion { kind: u16 },
    #[error("Task kind {kind} has an invalid input limit")]
    InvalidInputLimit { kind: u16 },
    #[error("Task kind {kind} has an invalid result limit")]
    InvalidResultLimit { kind: u16 },
    #[error(
        "Task kind {kind} exceeds the limit of {} registered declarations",
        crate::storage::MAX_STORE_DECLARATIONS
    )]
    TooManyDeclarations { kind: u16 },
    #[error("Task kind {kind} declares dead_letter, which requires durable Task storage")]
    DeadLetterRequiresDurable { kind: u16 },
    #[error("Task kind {kind} declares dead_letter, which only applies to normal Tasks that are not graph children")]
    DeadLetterNotNormal { kind: u16 },
    #[error("Task kind {kind} declares a queue that is not configured in the Task queues")]
    UnknownQueue { kind: u16 },
    #[error("Task kind {kind} declares a queue, which only applies to normal Tasks")]
    QueueNotNormal { kind: u16 },
}
