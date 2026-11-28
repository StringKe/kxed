use super::{ResultReadError, TaskControlError, TaskLookupError, TaskStatusError, TaskSubmitError};
use crate::task::storage::TaskStoreError;
use crate::task::{CronControlError, CronLookupError, CronReadError, CronScheduleError};
use crate::task::{TaskId, TaskOptionsError, TriggerError};
use kxed_core::{AppErr, CallFailure, StatusCode};

fn check(error: impl Into<AppErr>, status: StatusCode, code: &str) -> AppErr {
    let error = error.into();
    assert_eq!(error.status(), status, "{error}");
    assert_eq!(error.code(), Some(code), "{error}");
    error
}

#[test]
fn submission_errors_map_to_their_http_class() {
    use TaskSubmitError as E;
    let unavailable = StatusCode::SERVICE_UNAVAILABLE;
    check(E::Closed, unavailable, "task_closed");
    check(E::NoExecutor, unavailable, "task_no_executor");
    check(E::AdmissionTimeout, unavailable, "task_admission_timeout");
    check(E::ResultsFull, unavailable, "task_result_capacity_exceeded");
    check(E::TooLarge, StatusCode::PAYLOAD_TOO_LARGE, "task_too_large");
    check(
        E::InvalidTrigger(TriggerError::ZeroDelay),
        StatusCode::BAD_REQUEST,
        "task_invalid_trigger",
    );
    check(
        E::IdempotencyConflict,
        StatusCode::CONFLICT,
        "task_idempotency_conflict",
    );
    check(
        E::CancelledBeforeAdmission,
        StatusCode::CONFLICT,
        "task_cancelled",
    );
    check(
        E::Storage(TaskStoreError::Overloaded),
        unavailable,
        "task_storage_busy",
    );
    check(
        E::Storage(TaskStoreError::Unavailable),
        unavailable,
        "task_storage_unavailable",
    );
    let internal = StatusCode::INTERNAL_SERVER_ERROR;
    for forbidden in [
        check(E::ForbiddenOrigin, internal, "task_origin_forbidden"),
        check(
            CronScheduleError::ForbiddenOrigin,
            internal,
            "task_origin_forbidden",
        ),
    ] {
        assert_eq!(
            CallFailure::class(&forbidden),
            kxed_core::FailureClass::Settled
        );
    }
    for message in [
        E::ForbiddenOrigin.to_string(),
        CronScheduleError::ForbiddenOrigin.to_string(),
    ] {
        assert!(message.contains("triggered by an emit"), "{message}");
        assert!(message.contains("#[on(E, durable)]"), "{message}");
    }
    let unsupported = check(
        E::TransactionUnsupported,
        internal,
        "task_transaction_unsupported",
    );
    assert_eq!(
        CallFailure::class(&unsupported),
        kxed_core::FailureClass::Settled
    );
    assert!(
        unsupported.to_string().contains("tasks.storage.url"),
        "{unsupported}"
    );
    let wrong = check(
        E::Storage(TaskStoreError::TransactionWrongDatabase),
        internal,
        "task_transaction_database_mismatch",
    );
    assert_eq!(CallFailure::class(&wrong), kxed_core::FailureClass::Settled);
    assert!(wrong.to_string().contains("tasks.storage.url"), "{wrong}");
    for error in [
        E::InvalidOptions(TaskOptionsError::InvalidResultLimit),
        E::Serialization,
        E::Storage(TaskStoreError::SchemaMismatch),
    ] {
        assert_eq!(
            check(error, internal, "task_internal").to_string(),
            "internal error"
        );
    }
    let options = check(
        TaskOptionsError::InvalidRetryAttempts,
        internal,
        "task_internal",
    );
    assert_eq!(options.to_string(), "internal error");
    check(
        E::InvalidOptions(TaskOptionsError::IdempotencyKeyTooLong),
        StatusCode::BAD_REQUEST,
        "task_invalid_idempotency_key",
    );
    check(
        CronScheduleError::InvalidOptions(TaskOptionsError::CronAbsoluteDeadline),
        internal,
        "task_internal",
    );
    check(
        CronScheduleError::InvalidOptions(TaskOptionsError::EmptyAffinityKey),
        StatusCode::BAD_REQUEST,
        "task_invalid_affinity_key",
    );
}

#[test]
fn an_unknown_commit_answers_504_with_the_task_id() {
    let id = TaskId::from_bytes([5; 16]);
    let error = check(
        TaskSubmitError::Storage(TaskStoreError::CommitUnknown(id)),
        StatusCode::GATEWAY_TIMEOUT,
        "task_commit_unknown",
    );
    assert_eq!(error.detail("task_id"), Some(id.to_string().as_str()));
}

#[test]
fn read_and_control_errors_map_to_their_http_class() {
    check(
        ResultReadError::ResultExpired,
        StatusCode::GONE,
        "task_result_expired",
    );
    check(
        ResultReadError::NotFound,
        StatusCode::NOT_FOUND,
        "task_not_found",
    );
    for expired in [
        AppErr::from(TaskLookupError::Expired),
        AppErr::from(TaskStatusError::Expired),
    ] {
        check(expired, StatusCode::GONE, "task_result_expired");
    }
    check(
        TaskLookupError::NotFound,
        StatusCode::NOT_FOUND,
        "task_not_found",
    );
    check(
        TaskStatusError::NotFound,
        StatusCode::NOT_FOUND,
        "task_not_found",
    );
    check(
        TaskControlError::Timeout,
        StatusCode::GATEWAY_TIMEOUT,
        "task_timeout",
    );
    check(
        TaskStatusError::OwnerUnavailable,
        StatusCode::SERVICE_UNAVAILABLE,
        "task_owner_unavailable",
    );
    check(
        TaskLookupError::TypeMismatch {
            expected_kind: 40,
            actual_kind: 41,
        },
        StatusCode::NOT_FOUND,
        "task_not_found",
    );
    check(
        CronLookupError::SchemaMismatch,
        StatusCode::NOT_FOUND,
        "task_not_found",
    );
    check(
        CronLookupError::InvalidId(crate::task::ParseCronScheduleIdError),
        StatusCode::BAD_REQUEST,
        "task_invalid_id",
    );
    check(
        CronControlError::Unavailable,
        StatusCode::SERVICE_UNAVAILABLE,
        "task_owner_unavailable",
    );
    check(
        TaskControlError::InvalidLimit,
        StatusCode::BAD_REQUEST,
        "task_invalid_page",
    );
    check(
        TaskControlError::InvalidId(crate::task::ParseTaskIdError),
        StatusCode::BAD_REQUEST,
        "task_invalid_id",
    );
    check(
        CronReadError::InvalidCursor,
        StatusCode::BAD_REQUEST,
        "task_invalid_page",
    );
    check(
        CronScheduleError::NoScheduler,
        StatusCode::SERVICE_UNAVAILABLE,
        "task_no_executor",
    );
}
