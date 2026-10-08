//! 直接经存储句柄调用时拿到的 `TaskStoreError`，按与提交错误相同的口径分类与响应；选项校验错误的分类在 `input`。

use super::class::{classify, storage_code};
use super::http::storage;
use crate::storage::TaskStoreError;
use kxed_core::{AppErr, CallFailure, FailureClass};

impl CallFailure for TaskStoreError {
    fn code(&self) -> &'static str {
        storage_code(self)
    }

    fn class(&self) -> FailureClass {
        classify(self.is_retryable(), self.may_have_committed())
    }
}

impl From<TaskStoreError> for AppErr {
    fn from(error: TaskStoreError) -> Self {
        storage(&error, &error)
    }
}

#[cfg(test)]
mod tests {
    use super::super::class::INTERNAL;
    use super::*;
    use crate::TaskId;
    use crate::TaskOptionsError;
    use kxed_core::StatusCode;

    #[test]
    fn store_errors_classify_and_respond_like_submission_storage_errors() {
        let cases = [
            (
                TaskStoreError::Unavailable,
                StatusCode::SERVICE_UNAVAILABLE,
                "task_storage_unavailable",
                FailureClass::NotExecuted,
            ),
            (
                TaskStoreError::Overloaded,
                StatusCode::SERVICE_UNAVAILABLE,
                "task_storage_overloaded",
                FailureClass::NotExecuted,
            ),
            (
                TaskStoreError::CommitUnknown(TaskId::from_bytes([7; 16])),
                StatusCode::GATEWAY_TIMEOUT,
                "commit_unknown",
                FailureClass::Indeterminate,
            ),
            (
                TaskStoreError::IdempotencyConflict,
                StatusCode::CONFLICT,
                "task_idempotency_conflict",
                FailureClass::Settled,
            ),
            (
                TaskStoreError::CorruptRecord,
                StatusCode::INTERNAL_SERVER_ERROR,
                INTERNAL,
                FailureClass::Settled,
            ),
        ];
        for (error, status, code, class) in cases {
            assert_eq!(CallFailure::code(&error), code, "{error}");
            assert_eq!(error.class(), class, "{error}");
            let response = AppErr::from(error);
            assert_eq!(response.status(), status, "{error}");
            assert_eq!(response.code(), Some(code), "{error}");
            assert_eq!(response.retry_class(), class, "{error}");
        }
    }

    #[test]
    fn invalid_options_are_settled_internal_errors() {
        let error = TaskOptionsError::InvalidResultLimit;
        assert_eq!(CallFailure::code(&error), INTERNAL);
        assert_eq!(error.class(), FailureClass::Settled);
        let response = AppErr::from(error);
        assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(response.code(), Some(INTERNAL));
        assert_eq!(response.retry_class(), FailureClass::Settled);
    }
}
