use super::{ResultReadError, TaskControlError, TaskLookupError, TaskStatusError, TaskSubmitError};
use crate::storage::TaskStoreError;
use crate::{CronControlError, CronLookupError, CronReadError, CronScheduleError, TaskId};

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

impl TaskStatusError {
    pub fn is_retryable(&self) -> bool {
        match self {
            Self::OwnerUnavailable => true,
            Self::Storage(error) => error.is_retryable(),
            _ => false,
        }
    }
}

impl TaskControlError {
    pub fn is_retryable(&self) -> bool {
        match self {
            Self::OwnerUnavailable | Self::Timeout => true,
            Self::Storage(error) => error.is_retryable(),
            _ => false,
        }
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

impl TaskLookupError {
    pub fn is_retryable(&self) -> bool {
        match self {
            Self::OwnerUnavailable => true,
            Self::Storage(error) => error.is_retryable(),
            _ => false,
        }
    }
}

impl CronScheduleError {
    pub fn is_retryable(&self) -> bool {
        match self {
            Self::Closed | Self::NoScheduler | Self::AdmissionTimeout => true,
            Self::Storage(error) => error.is_retryable(),
            _ => false,
        }
    }
}

impl CronLookupError {
    pub fn is_retryable(&self) -> bool {
        matches!(self, Self::Storage(error) if error.is_retryable())
    }
}

impl CronControlError {
    pub fn is_retryable(&self) -> bool {
        match self {
            Self::Unavailable => true,
            Self::Storage(error) => error.is_retryable(),
            _ => false,
        }
    }
}

impl CronReadError {
    pub fn is_retryable(&self) -> bool {
        match self {
            Self::Unavailable => true,
            Self::Storage(error) => error.is_retryable(),
            _ => false,
        }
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
}
