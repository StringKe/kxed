use super::super::{
    ResultReadError, TaskControlError, TaskLookupError, TaskStatusError, TaskSubmitError,
};
use crate::task::storage::TaskStoreError;
use crate::task::{CronControlError, CronLookupError, CronReadError, CronScheduleError};
use crate::task::{TaskId, TaskOptionsError, TriggerError};
use kxed_core::{AppErr, CallFailure, StatusCode};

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
        TaskControlError::InvalidId(crate::task::ParseTaskIdError),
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
        CronLookupError::InvalidId(crate::task::ParseCronScheduleIdError),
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
