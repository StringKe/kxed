use crate::TaskMode;
use std::fmt::{Display, Formatter};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TaskRegistrationError {
    DuplicateKind(u16),
    DuplicateIdentity {
        identity: &'static str,
        version: u32,
    },
    ModeMismatch {
        kind: u16,
        declared: TaskMode,
    },
    ChildNotRegistered {
        kind: u16,
    },
    ChildModeMismatch {
        kind: u16,
        declared: TaskMode,
    },
    ChildTypeMismatch {
        kind: u16,
    },
    ReservedKind {
        kind: u16,
    },
    InvalidIdentity {
        kind: u16,
    },
    InvalidVersion {
        kind: u16,
    },
    InvalidInputLimit {
        kind: u16,
    },
    InvalidResultLimit {
        kind: u16,
    },
}

impl Display for TaskRegistrationError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::DuplicateKind(kind) => {
                write!(formatter, "Task kind {kind} is already registered")
            }
            Self::DuplicateIdentity { identity, version } => write!(
                formatter,
                "Task identity {identity} version {version} is already registered"
            ),
            Self::ModeMismatch { kind, declared } => write!(
                formatter,
                "Task kind {kind} declares incompatible mode {declared:?}"
            ),
            Self::ChildNotRegistered { kind } => {
                write!(formatter, "Task child kind {kind} is not registered")
            }
            Self::ChildModeMismatch { kind, declared } => write!(
                formatter,
                "Task child kind {kind} has incompatible mode {declared:?}"
            ),
            Self::ChildTypeMismatch { kind } => write!(
                formatter,
                "Task child kind {kind} has an incompatible schema"
            ),
            Self::ReservedKind { kind } => write!(formatter, "Task kind {kind} is reserved"),
            Self::InvalidIdentity { kind } => {
                write!(formatter, "Task kind {kind} has an invalid identity")
            }
            Self::InvalidVersion { kind } => {
                write!(formatter, "Task kind {kind} has an invalid schema version")
            }
            Self::InvalidInputLimit { kind } => {
                write!(formatter, "Task kind {kind} has an invalid input limit")
            }
            Self::InvalidResultLimit { kind } => {
                write!(formatter, "Task kind {kind} has an invalid result limit")
            }
        }
    }
}

impl std::error::Error for TaskRegistrationError {}
