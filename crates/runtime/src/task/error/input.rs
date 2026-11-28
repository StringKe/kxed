//! 由调用方给出的值构造失败（幂等键、亲和 key、截止时刻、trigger、id 与游标文本）直接经 `?` 映射为 400 与稳定错误码；代码内固定配置违规映射为 500 `task_internal`。

use super::class::INTERNAL;
use super::http::respond;
use super::TriggerError;
use crate::task::{
    ParseCronOccurrenceIdError, ParseCronScheduleIdError, ParseDeadLetterCursorError,
    ParseTaskIdError, TaskKeyError, TaskOptionsError,
};
use kxed_core::{AppErr, CallFailure, FailureClass, StatusCode};

pub(super) fn options_code(error: &TaskOptionsError) -> &'static str {
    use TaskOptionsError as E;
    match error {
        E::EmptyIdempotencyKey | E::IdempotencyKeyTooLong => "task_invalid_idempotency_key",
        E::EmptyAffinityKey | E::AffinityKeyTooLong | E::AffinityKeyNotUtf8 => {
            "task_invalid_affinity_key"
        }
        E::DeadlineNotFuture | E::DeadlineBeforeTrigger => "task_invalid_deadline",
        E::InvalidExclusiveKey => "task_invalid_exclusive_key",
        E::InvalidUniqueKey => "task_invalid_unique_key",
        E::InvalidUniquePeriod => "task_invalid_unique_period",
        _ => INTERNAL,
    }
}

impl CallFailure for TaskOptionsError {
    fn code(&self) -> &'static str {
        options_code(self)
    }

    fn class(&self) -> FailureClass {
        FailureClass::Settled
    }
}

impl CallFailure for TriggerError {
    fn code(&self) -> &'static str {
        "task_invalid_trigger"
    }

    fn class(&self) -> FailureClass {
        FailureClass::Settled
    }
}

impl CallFailure for TaskKeyError {
    fn code(&self) -> &'static str {
        match self {
            Self::Empty | Self::TooLong { .. } => "task_invalid_key",
        }
    }

    fn class(&self) -> FailureClass {
        FailureClass::Settled
    }
}

macro_rules! parse_id_failure {
    ($($error:ty),+) => {$(
        impl CallFailure for $error {
            fn code(&self) -> &'static str {
                "task_invalid_id"
            }

            fn class(&self) -> FailureClass {
                FailureClass::Settled
            }
        }

        impl From<$error> for AppErr {
            fn from(error: $error) -> Self {
                respond(&error, StatusCode::BAD_REQUEST, error.to_string())
            }
        }
    )+};
}

parse_id_failure!(
    ParseTaskIdError,
    ParseCronScheduleIdError,
    ParseCronOccurrenceIdError
);

impl CallFailure for ParseDeadLetterCursorError {
    fn code(&self) -> &'static str {
        "task_invalid_page"
    }

    fn class(&self) -> FailureClass {
        FailureClass::Settled
    }
}

impl From<ParseDeadLetterCursorError> for AppErr {
    fn from(error: ParseDeadLetterCursorError) -> Self {
        respond(&error, StatusCode::BAD_REQUEST, error.to_string())
    }
}

impl From<TaskOptionsError> for AppErr {
    fn from(error: TaskOptionsError) -> Self {
        respond(&error, StatusCode::BAD_REQUEST, error.to_string())
    }
}

impl From<TriggerError> for AppErr {
    fn from(error: TriggerError) -> Self {
        respond(&error, StatusCode::BAD_REQUEST, error.to_string())
    }
}

impl From<TaskKeyError> for AppErr {
    fn from(error: TaskKeyError) -> Self {
        respond(&error, StatusCode::BAD_REQUEST, error.to_string())
    }
}
