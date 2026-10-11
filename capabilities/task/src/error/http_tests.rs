use super::{ResultReadError, TaskControlError, TaskLookupError, TaskStatusError, TaskSubmitError};
use crate::storage::TaskStoreError;
use crate::{CronControlError, CronLookupError, CronReadError, CronScheduleError};
use crate::{TaskId, TaskOptionsError, TriggerError};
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
    check(E::ResultsFull, unavailable, "task_results_full");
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
        "task_storage_overloaded",
    );
    check(
        E::Storage(TaskStoreError::Unavailable),
        unavailable,
        "task_storage_unavailable",
    );
    let internal = StatusCode::INTERNAL_SERVER_ERROR;
    for forbidden in [
        check(E::ForbiddenOrigin, internal, "task_forbidden_origin"),
        check(
            CronScheduleError::ForbiddenOrigin,
            internal,
            "task_forbidden_origin",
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
        "task_transaction_wrong_database",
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
        "commit_unknown",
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
        CronLookupError::InvalidId(crate::ParseCronScheduleIdError),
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
        TaskControlError::InvalidId(crate::ParseTaskIdError),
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

/// 响应的 code 与 `CallFailure::code` 一致；503 当且仅当可重试，504 当且仅当可能已执行。
fn classified<E: CallFailure + Clone + Into<AppErr>>(errors: impl IntoIterator<Item = E>) {
    for error in errors {
        let response: AppErr = error.clone().into();
        assert_eq!(response.code(), Some(error.code()), "{error}");
        assert_eq!(
            response.status() == StatusCode::SERVICE_UNAVAILABLE,
            error.class() == kxed_core::FailureClass::NotExecuted,
            "{error}"
        );
        assert_eq!(
            response.status() == StatusCode::GATEWAY_TIMEOUT,
            error.may_have_executed(),
            "{error}"
        );
    }
}

fn stores() -> Vec<TaskStoreError> {
    vec![
        TaskStoreError::Unavailable,
        TaskStoreError::Overloaded,
        TaskStoreError::CommitUnknown(TaskId::from_bytes([7; 16])),
        TaskStoreError::IdempotencyConflict,
        TaskStoreError::SchemaMismatch,
        TaskStoreError::CorruptRecord,
        TaskStoreError::TransactionWrongDatabase,
    ]
}

#[test]
fn every_task_error_maps_by_its_call_failure_class() {
    use TaskSubmitError as S;
    let mut submit = vec![
        S::Closed,
        S::ForbiddenOrigin,
        S::CancelledBeforeAdmission,
        S::NoExecutor,
        S::TooLarge,
        S::InvalidTrigger(TriggerError::ZeroDelay),
        S::InvalidOptions(TaskOptionsError::InvalidResultLimit),
        S::InvalidOptions(TaskOptionsError::DeadlineNotFuture),
        S::IdempotencyConflict,
        S::AdmissionTimeout,
        S::ResultsFull,
        S::TransactionUnsupported,
        S::Serialization,
    ];
    submit.extend(stores().into_iter().map(S::Storage));
    classified(submit);
    let mut status = vec![
        TaskStatusError::OwnerUnavailable,
        TaskStatusError::NotFound,
        TaskStatusError::Expired,
    ];
    status.extend(stores().into_iter().map(TaskStatusError::Storage));
    classified(status);
    let mut control = vec![
        TaskControlError::Timeout,
        TaskControlError::OwnerUnavailable,
        TaskControlError::Closed,
        TaskControlError::NotFound,
        TaskControlError::InvalidLimit,
        TaskControlError::InvalidId(crate::ParseTaskIdError),
    ];
    control.extend(stores().into_iter().map(TaskControlError::Storage));
    classified(control);
    let mut read = vec![
        ResultReadError::ResultExpired,
        ResultReadError::Codec,
        ResultReadError::NotFound,
        ResultReadError::OwnerUnavailable,
    ];
    read.extend(stores().into_iter().map(ResultReadError::Storage));
    classified(read);
    let mut lookup = vec![
        TaskLookupError::NotFound,
        TaskLookupError::Expired,
        TaskLookupError::OwnerUnavailable,
        TaskLookupError::TypeMismatch {
            expected_kind: 1,
            actual_kind: 2,
        },
    ];
    lookup.extend(stores().into_iter().map(TaskLookupError::Storage));
    classified(lookup);
    let mut schedule = vec![
        CronScheduleError::Closed,
        CronScheduleError::ForbiddenOrigin,
        CronScheduleError::NoExecutor,
        CronScheduleError::TooLarge,
        CronScheduleError::InvalidSchedule(TriggerError::CronNoFuture),
        CronScheduleError::InvalidOptions(TaskOptionsError::EmptyIdempotencyKey),
        CronScheduleError::AdmissionTimeout,
        CronScheduleError::Serialization,
        CronScheduleError::NoScheduler,
        CronScheduleError::InvalidName,
    ];
    schedule.extend(stores().into_iter().map(CronScheduleError::Storage));
    classified(schedule);
    let mut cron_lookup = vec![
        CronLookupError::InvalidId(crate::ParseCronScheduleIdError),
        CronLookupError::NotFound,
        CronLookupError::SchemaMismatch,
        CronLookupError::Closed,
    ];
    cron_lookup.extend(stores().into_iter().map(CronLookupError::Storage));
    classified(cron_lookup);
    let mut cron_control = vec![CronControlError::Unavailable, CronControlError::Closed];
    cron_control.extend(stores().into_iter().map(CronControlError::Storage));
    classified(cron_control);
    let mut cron_read = vec![
        CronReadError::InvalidLimit,
        CronReadError::InvalidCursor,
        CronReadError::Unavailable,
        CronReadError::Closed,
        CronReadError::UnknownTask("Renamed".to_owned()),
    ];
    cron_read.extend(stores().into_iter().map(CronReadError::Storage));
    classified(cron_read);
}

#[test]
fn expired_results_are_permanent_and_never_executed() {
    let expired: [&dyn CallFailure; 3] = [
        &TaskLookupError::Expired,
        &TaskStatusError::Expired,
        &ResultReadError::ResultExpired,
    ];
    for error in expired {
        assert_eq!(error.class(), kxed_core::FailureClass::Settled, "{error}");
        assert!(!error.may_have_executed(), "{error}");
        assert_eq!(error.code(), "task_result_expired");
    }
}
