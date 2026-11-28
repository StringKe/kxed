use super::input::options_code;
use super::{
    MapEmitError, ResultReadError, TaskControlError, TaskLookupError, TaskStatusError,
    TaskSubmitError,
};
use crate::task::storage::TaskStoreError;
use crate::task::{
    CronControlError, CronLookupError, CronReadError, CronScheduleError, CronTriggerError, TaskId,
};
use kxed_core::{CallFailure, FailureClass};

/// 原文只进日志、响应体固定为 `internal error` 的错误共用这个 code。
pub(super) const INTERNAL: &str = "task_internal";

/// 每进程订阅里提交 Task 是代码写法问题，与存储故障分开计数与告警。
pub(super) const FORBIDDEN_ORIGIN: &str = "task_origin_forbidden";

pub(super) fn storage_code(error: &TaskStoreError) -> &'static str {
    match error {
        TaskStoreError::CommitUnknown(_) | TaskStoreError::CronCommitUnknown(_) => {
            "task_commit_unknown"
        }
        TaskStoreError::Unavailable => "task_storage_unavailable",
        TaskStoreError::Overloaded => "task_storage_busy",
        TaskStoreError::IdempotencyConflict => "task_idempotency_conflict",
        TaskStoreError::TransactionWrongDatabase => "task_transaction_database_mismatch",
        _ => INTERNAL,
    }
}

impl TaskSubmitError {
    pub fn commit_unknown_id(&self) -> Option<TaskId> {
        match self {
            Self::Storage(TaskStoreError::CommitUnknown(id)) => Some(*id),
            _ => None,
        }
    }
}

/// 只有 `Storage` 的确认丢失可能已接纳，调用方按 `commit_unknown_id` 查询而不是重新提交。
impl CallFailure for TaskSubmitError {
    fn code(&self) -> &'static str {
        match self {
            Self::Closed => "task_closed",
            Self::NoExecutor => "task_no_executor",
            Self::AdmissionTimeout => "task_admission_timeout",
            Self::ResultsFull => "task_result_capacity_exceeded",
            Self::TooLarge => "task_too_large",
            Self::InvalidTrigger(_) => "task_invalid_trigger",
            Self::IdempotencyConflict => "task_idempotency_conflict",
            Self::CancelledBeforeAdmission => "task_cancelled",
            Self::Storage(error) => storage_code(error),
            Self::InvalidOptions(error) => options_code(error),
            Self::ForbiddenOrigin => FORBIDDEN_ORIGIN,
            Self::TransactionUnsupported => "task_transaction_unsupported",
            Self::Serialization => INTERNAL,
        }
    }

    fn class(&self) -> FailureClass {
        match self {
            Self::Closed | Self::NoExecutor | Self::AdmissionTimeout | Self::ResultsFull => {
                FailureClass::NotExecuted
            }
            Self::Storage(error) => error.class(),
            _ => FailureClass::Settled,
        }
    }
}

/// `AdmissionTimeout` 只在占到容量前返回。持久图的 `Closed` 可能发生在追加已提交、确认丢失之后，但 child 按键与序号幂等，map 重放得到同一批记录。
impl CallFailure for MapEmitError {
    fn code(&self) -> &'static str {
        match self {
            Self::DuplicateKey(_) => "task_map_key_conflict",
            Self::Sealed | Self::AlreadySealed => "task_map_seal_conflict",
            Self::Cancelled => "task_cancelled",
            Self::DeadlineExceeded => "task_deadline_exceeded",
            Self::Capacity => "task_map_capacity_exceeded",
            Self::AdmissionTimeout => "task_admission_timeout",
            Self::Closed => "task_map_closed",
            Self::Serialization => INTERNAL,
        }
    }

    fn class(&self) -> FailureClass {
        match self {
            Self::AdmissionTimeout => FailureClass::NotExecuted,
            Self::Closed => FailureClass::Indeterminate,
            _ => FailureClass::Settled,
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
        match self {
            Self::OwnerUnavailable => FailureClass::NotExecuted,
            Self::Storage(error) => error.class(),
            _ => FailureClass::Settled,
        }
    }
}

/// 控制请求超时可能已经生效，不算可重试；取消本身幂等，业务可以自行重发。
impl CallFailure for TaskControlError {
    fn code(&self) -> &'static str {
        match self {
            Self::Storage(error) => storage_code(error),
            Self::Timeout => "task_timeout",
            Self::OwnerUnavailable => "task_owner_unavailable",
            Self::Closed => "task_closed",
            Self::NotFound => "task_not_found",
            Self::InvalidLimit => "task_invalid_page",
            Self::InvalidId(_) => "task_invalid_id",
            Self::TooLarge { .. } => "task_too_large",
            Self::LeaseLost => "task_lease_lost",
            Self::SnoozeTooLong { .. } => "task_invalid_snooze",
            Self::Unsupported | Self::Codec => INTERNAL,
        }
    }

    fn class(&self) -> FailureClass {
        match self {
            Self::OwnerUnavailable | Self::Closed | Self::LeaseLost => FailureClass::NotExecuted,
            Self::Timeout => FailureClass::Indeterminate,
            Self::Storage(error) => error.class(),
            Self::NotFound
            | Self::InvalidLimit
            | Self::InvalidId(_)
            | Self::TooLarge { .. }
            | Self::SnoozeTooLong { .. }
            | Self::Unsupported
            | Self::Codec => FailureClass::Settled,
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
        match self {
            Self::OwnerUnavailable => FailureClass::NotExecuted,
            Self::Storage(error) => error.class(),
            _ => FailureClass::Settled,
        }
    }
}

impl CallFailure for TaskLookupError {
    fn code(&self) -> &'static str {
        match self {
            Self::Storage(error) => storage_code(error),
            Self::OwnerUnavailable => "task_owner_unavailable",
            Self::Expired => "task_result_expired",
            Self::InvalidId(_) => "task_invalid_id",
            Self::NotFound | Self::TypeMismatch { .. } | Self::SchemaMismatch { .. } => {
                "task_not_found"
            }
        }
    }

    fn class(&self) -> FailureClass {
        match self {
            Self::OwnerUnavailable => FailureClass::NotExecuted,
            Self::Storage(error) => error.class(),
            _ => FailureClass::Settled,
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
            Self::InvalidOptions(error) => options_code(error),
            Self::ForbiddenOrigin => FORBIDDEN_ORIGIN,
            Self::Serialization | Self::InvalidName => INTERNAL,
        }
    }

    fn class(&self) -> FailureClass {
        match self {
            Self::Closed | Self::NoExecutor | Self::NoScheduler | Self::AdmissionTimeout => {
                FailureClass::NotExecuted
            }
            Self::Storage(error) => error.class(),
            _ => FailureClass::Settled,
        }
    }
}

impl CallFailure for CronLookupError {
    fn code(&self) -> &'static str {
        match self {
            Self::Storage(error) => storage_code(error),
            Self::InvalidId(_) => "task_invalid_id",
            Self::NotFound | Self::TypeMismatch { .. } | Self::SchemaMismatch => "task_not_found",
            Self::Closed => "task_closed",
        }
    }

    fn class(&self) -> FailureClass {
        match self {
            Self::Storage(error) => error.class(),
            Self::Closed => FailureClass::NotExecuted,
            _ => FailureClass::Settled,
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
        match self {
            Self::Unavailable | Self::Closed => FailureClass::NotExecuted,
            Self::Storage(error) => error.class(),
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
            Self::UnknownTask(_) => "task_not_found",
        }
    }

    fn class(&self) -> FailureClass {
        match self {
            Self::Unavailable | Self::Closed => FailureClass::NotExecuted,
            Self::Storage(error) => error.class(),
            _ => FailureClass::Settled,
        }
    }
}

/// 立即触发由查找与接纳两步组成，code 与分类沿用失败那一步的错误。
impl CallFailure for CronTriggerError {
    fn code(&self) -> &'static str {
        match self {
            Self::Lookup(error) => error.code(),
            Self::Submit(error) => error.code(),
            Self::ProcessLocal => "task_shared_storage_required",
        }
    }

    fn class(&self) -> FailureClass {
        match self {
            Self::Lookup(error) => error.class(),
            Self::Submit(error) => error.class(),
            Self::ProcessLocal => FailureClass::NotExecuted,
        }
    }
}
