use super::{ResultReadError, TaskControlError, TaskLookupError, TaskStatusError, TaskSubmitError};
use crate::storage::TaskStoreError;
use crate::{CronControlError, CronLookupError, CronReadError, CronScheduleError, TaskId};
use kxed_core::{CallFailure, FailureClass};

/// 原文只进日志、响应体固定为 `internal error` 的错误共用这个 code。
pub(super) const INTERNAL: &str = "task_internal";

fn classify(retryable: bool, may_have_executed: bool) -> FailureClass {
    if retryable {
        FailureClass::NotExecuted
    } else if may_have_executed {
        FailureClass::Indeterminate
    } else {
        FailureClass::Settled
    }
}

fn storage_code(error: &TaskStoreError) -> &'static str {
    match error {
        TaskStoreError::CommitUnknown(_) | TaskStoreError::CronCommitUnknown(_) => "commit_unknown",
        TaskStoreError::Unavailable => "task_storage_unavailable",
        TaskStoreError::Overloaded => "task_storage_overloaded",
        TaskStoreError::IdempotencyConflict => "task_idempotency_conflict",
        _ => INTERNAL,
    }
}

impl TaskSubmitError {
    /// Task 确定没有被接纳，稍后原样重试可能成功。
    pub fn is_retryable(&self) -> bool {
        match self {
            Self::Closed | Self::NoExecutor | Self::AdmissionTimeout | Self::ResultsFull => true,
            Self::Storage(error) => error.is_retryable(),
            _ => false,
        }
    }

    /// 接纳可能已经提交，handler 可能已经运行：调用方应按 `commit_unknown_id` 查询，而不是重新提交。
    pub fn may_have_executed(&self) -> bool {
        matches!(self, Self::Storage(error) if error.may_have_committed())
    }

    pub fn commit_unknown_id(&self) -> Option<TaskId> {
        match self {
            Self::Storage(TaskStoreError::CommitUnknown(id)) => Some(*id),
            _ => None,
        }
    }
}

impl CallFailure for TaskSubmitError {
    fn code(&self) -> &'static str {
        match self {
            Self::Closed => "task_closed",
            Self::NoExecutor => "task_no_executor",
            Self::AdmissionTimeout => "task_admission_timeout",
            Self::ResultsFull => "task_results_full",
            Self::TooLarge => "task_too_large",
            Self::InvalidTrigger(_) => "task_invalid_trigger",
            Self::IdempotencyConflict => "task_idempotency_conflict",
            Self::CancelledBeforeAdmission => "task_cancelled",
            Self::Storage(error) => storage_code(error),
            Self::InvalidOptions(_)
            | Self::ForbiddenOrigin
            | Self::TransactionUnsupported
            | Self::Serialization => INTERNAL,
        }
    }

    fn class(&self) -> FailureClass {
        classify(
            TaskSubmitError::is_retryable(self),
            TaskSubmitError::may_have_executed(self),
        )
    }
}

impl TaskStatusError {
    pub fn is_retryable(&self) -> bool {
        match self {
            Self::OwnerUnavailable => true,
            Self::Storage(error) => error.is_retryable(),
            _ => false,
        }
    }
}

impl CallFailure for TaskStatusError {
    fn code(&self) -> &'static str {
        match self {
            Self::Storage(error) => storage_code(error),
            Self::OwnerUnavailable => "task_owner_unavailable",
            Self::NotFound => "task_not_found",
            Self::Expired => "task_result_expired",
        }
    }

    fn class(&self) -> FailureClass {
        classify(
            TaskStatusError::is_retryable(self),
            matches!(self, Self::Storage(error) if error.may_have_committed()),
        )
    }
}

impl TaskControlError {
    /// 控制请求超时可能已经生效，不算可重试；取消本身幂等，业务可以自行重发。
    pub fn is_retryable(&self) -> bool {
        match self {
            Self::OwnerUnavailable | Self::Closed => true,
            Self::Storage(error) => error.is_retryable(),
            _ => false,
        }
    }
}

impl CallFailure for TaskControlError {
    fn code(&self) -> &'static str {
        match self {
            Self::Storage(error) => storage_code(error),
            Self::Timeout => "task_timeout",
            Self::OwnerUnavailable => "task_owner_unavailable",
            Self::Closed => "task_closed",
            Self::NotFound => "task_not_found",
        }
    }

    fn class(&self) -> FailureClass {
        let may_have_executed = match self {
            Self::Timeout => true,
            Self::Storage(error) => error.may_have_committed(),
            _ => false,
        };
        classify(TaskControlError::is_retryable(self), may_have_executed)
    }
}

impl ResultReadError {
    pub fn is_retryable(&self) -> bool {
        match self {
            Self::OwnerUnavailable => true,
            Self::Storage(error) => error.is_retryable(),
            _ => false,
        }
    }
}

impl CallFailure for ResultReadError {
    fn code(&self) -> &'static str {
        match self {
            Self::Storage(error) => storage_code(error),
            Self::ResultExpired => "task_result_expired",
            Self::Codec => INTERNAL,
            Self::NotFound => "task_not_found",
            Self::OwnerUnavailable => "task_owner_unavailable",
        }
    }

    fn class(&self) -> FailureClass {
        classify(
            ResultReadError::is_retryable(self),
            matches!(self, Self::Storage(error) if error.may_have_committed()),
        )
    }
}

impl TaskLookupError {
    pub fn is_retryable(&self) -> bool {
        match self {
            Self::OwnerUnavailable => true,
            Self::Storage(error) => error.is_retryable(),
            _ => false,
        }
    }
}

impl CallFailure for TaskLookupError {
    fn code(&self) -> &'static str {
        match self {
            Self::Storage(error) => storage_code(error),
            Self::OwnerUnavailable => "task_owner_unavailable",
            Self::Expired => "task_result_expired",
            Self::NotFound | Self::TypeMismatch { .. } | Self::SchemaMismatch { .. } => {
                "task_not_found"
            }
        }
    }

    fn class(&self) -> FailureClass {
        classify(
            TaskLookupError::is_retryable(self),
            matches!(self, Self::Storage(error) if error.may_have_committed()),
        )
    }
}

impl CronScheduleError {
    pub fn is_retryable(&self) -> bool {
        match self {
            Self::Closed | Self::NoExecutor | Self::NoScheduler | Self::AdmissionTimeout => true,
            Self::Storage(error) => error.is_retryable(),
            _ => false,
        }
    }
}

impl CallFailure for CronScheduleError {
    fn code(&self) -> &'static str {
        match self {
            Self::Storage(error) => storage_code(error),
            Self::Closed => "task_closed",
            Self::NoExecutor | Self::NoScheduler => "task_no_executor",
            Self::AdmissionTimeout => "task_admission_timeout",
            Self::TooLarge => "task_too_large",
            Self::InvalidSchedule(_) => "task_invalid_trigger",
            Self::InvalidOptions(_) | Self::ForbiddenOrigin | Self::Serialization => INTERNAL,
        }
    }

    fn class(&self) -> FailureClass {
        classify(
            CronScheduleError::is_retryable(self),
            matches!(self, Self::Storage(error) if error.may_have_committed()),
        )
    }
}

impl CronLookupError {
    pub fn is_retryable(&self) -> bool {
        matches!(self, Self::Storage(error) if error.is_retryable())
    }
}

impl CallFailure for CronLookupError {
    fn code(&self) -> &'static str {
        match self {
            Self::Storage(error) => storage_code(error),
            Self::NotFound | Self::TypeMismatch { .. } | Self::SchemaMismatch => "task_not_found",
        }
    }

    fn class(&self) -> FailureClass {
        classify(
            CronLookupError::is_retryable(self),
            matches!(self, Self::Storage(error) if error.may_have_committed()),
        )
    }
}

impl CronControlError {
    pub fn is_retryable(&self) -> bool {
        match self {
            Self::Unavailable | Self::Closed => true,
            Self::Storage(error) => error.is_retryable(),
        }
    }
}

impl CallFailure for CronControlError {
    fn code(&self) -> &'static str {
        match self {
            Self::Storage(error) => storage_code(error),
            Self::Unavailable => "task_owner_unavailable",
            Self::Closed => "task_closed",
        }
    }

    fn class(&self) -> FailureClass {
        classify(
            CronControlError::is_retryable(self),
            matches!(self, Self::Storage(error) if error.may_have_committed()),
        )
    }
}

impl CronReadError {
    pub fn is_retryable(&self) -> bool {
        match self {
            Self::Unavailable | Self::Closed => true,
            Self::Storage(error) => error.is_retryable(),
            _ => false,
        }
    }
}

impl CallFailure for CronReadError {
    fn code(&self) -> &'static str {
        match self {
            Self::Storage(error) => storage_code(error),
            Self::InvalidLimit | Self::InvalidCursor => "task_invalid_page",
            Self::Unavailable => "task_owner_unavailable",
            Self::Closed => "task_closed",
        }
    }

    fn class(&self) -> FailureClass {
        classify(
            CronReadError::is_retryable(self),
            matches!(self, Self::Storage(error) if error.may_have_committed()),
        )
    }
}

#[cfg(test)]
mod tests {
    use crate::storage::TaskStoreError;
    use crate::{CronLookupError, TaskId, TaskSubmitError};
    use std::error::Error as _;

    #[test]
    fn wrapped_storage_errors_are_exposed_as_the_source() {
        let error = TaskSubmitError::Storage(TaskStoreError::Unavailable);
        let source = error.source().expect("storage error is the source");
        assert_eq!(
            source.downcast_ref::<TaskStoreError>(),
            Some(&TaskStoreError::Unavailable)
        );
    }

    #[test]
    fn cron_errors_read_as_sentences_not_variant_names() {
        assert_ne!(CronLookupError::NotFound.to_string(), "NotFound");
    }

    #[test]
    fn a_commit_unknown_submission_may_have_run_and_names_its_task() {
        let id = TaskId::from_bytes([3; 16]);
        let error = TaskSubmitError::Storage(TaskStoreError::CommitUnknown(id));
        assert!(error.may_have_executed());
        assert!(!error.is_retryable());
        assert_eq!(error.commit_unknown_id(), Some(id));
        assert!(TaskSubmitError::ResultsFull.is_retryable());
        assert!(!TaskSubmitError::ResultsFull.may_have_executed());
        assert!(!TaskSubmitError::TooLarge.is_retryable());
    }

    #[test]
    fn storage_failures_map_to_their_failure_class() {
        use kxed_core::{CallFailure, FailureClass};
        let overloaded = TaskSubmitError::Storage(TaskStoreError::Overloaded);
        assert_eq!(CallFailure::class(&overloaded), FailureClass::NotExecuted);
        let unknown =
            TaskSubmitError::Storage(TaskStoreError::CommitUnknown(TaskId::from_bytes([1; 16])));
        assert_eq!(CallFailure::class(&unknown), FailureClass::Indeterminate);
        assert_eq!(
            CallFailure::class(&TaskSubmitError::TooLarge),
            FailureClass::Settled
        );
    }
}
