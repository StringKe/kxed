use crate::task::storage::TaskStoreError;
use crate::task::{CronLookupError, TaskId, TaskSubmitError};
use kxed_core::{CallFailure, FailureClass};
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
    assert_eq!(error.class(), FailureClass::Indeterminate);
    assert_eq!(error.commit_unknown_id(), Some(id));
    assert_eq!(
        TaskSubmitError::ResultsFull.class(),
        FailureClass::NotExecuted
    );
    assert!(!TaskSubmitError::ResultsFull.may_have_executed());
    assert_eq!(TaskSubmitError::TooLarge.class(), FailureClass::Settled);
}

#[test]
fn map_emission_and_key_errors_map_by_whether_the_child_was_admitted() {
    use crate::task::{ChildKey, MapEmitError, TaskKeyError};
    use kxed_core::{AppErr, StatusCode};

    let duplicate = MapEmitError::DuplicateKey(ChildKey::new("a").unwrap());
    let cases = [
        (
            MapEmitError::AdmissionTimeout,
            "task_admission_timeout",
            FailureClass::NotExecuted,
            StatusCode::SERVICE_UNAVAILABLE,
        ),
        (
            MapEmitError::Closed,
            "task_map_closed",
            FailureClass::Indeterminate,
            StatusCode::GATEWAY_TIMEOUT,
        ),
        (
            duplicate,
            "task_map_key_conflict",
            FailureClass::Settled,
            StatusCode::CONFLICT,
        ),
        (
            MapEmitError::AlreadySealed,
            "task_map_seal_conflict",
            FailureClass::Settled,
            StatusCode::CONFLICT,
        ),
        (
            MapEmitError::Cancelled,
            "task_cancelled",
            FailureClass::Settled,
            StatusCode::CONFLICT,
        ),
        (
            MapEmitError::DeadlineExceeded,
            "task_deadline_exceeded",
            FailureClass::Settled,
            StatusCode::INTERNAL_SERVER_ERROR,
        ),
        (
            MapEmitError::Capacity,
            "task_map_capacity_exceeded",
            FailureClass::Settled,
            StatusCode::INTERNAL_SERVER_ERROR,
        ),
        (
            MapEmitError::Serialization,
            "task_internal",
            FailureClass::Settled,
            StatusCode::INTERNAL_SERVER_ERROR,
        ),
    ];
    for (error, code, class, status) in cases {
        assert_eq!((error.code(), error.class()), (code, class), "{error:?}");
        assert_eq!(
            error.may_have_executed(),
            class == FailureClass::Indeterminate
        );
        let response = AppErr::from(error);
        assert_eq!((response.status(), response.code()), (status, Some(code)));
    }
    let key = ChildKey::new("").expect_err("an empty key is rejected");
    assert_eq!(key, TaskKeyError::Empty);
    assert_eq!(key.class(), FailureClass::Settled);
    let response = AppErr::from(key);
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    assert_eq!(response.code(), Some("task_invalid_key"));
}

#[test]
fn immediate_cron_triggers_report_the_step_that_failed() {
    use crate::task::{CronReadError, CronTriggerError};
    use kxed_core::{AppErr, StatusCode};

    let cases = [
        (
            CronTriggerError::ProcessLocal,
            "task_shared_storage_required",
            StatusCode::SERVICE_UNAVAILABLE,
        ),
        (
            CronTriggerError::Submit(TaskSubmitError::Closed),
            "task_closed",
            StatusCode::SERVICE_UNAVAILABLE,
        ),
        (
            CronTriggerError::Lookup(CronLookupError::NotFound),
            "task_not_found",
            StatusCode::NOT_FOUND,
        ),
    ];
    for (error, code, status) in cases {
        assert_eq!(error.code(), code, "{error:?}");
        let response = AppErr::from(error);
        assert_eq!((response.status(), response.code()), (status, Some(code)));
    }
    let unknown = AppErr::from(CronReadError::UnknownTask("Renamed".to_owned()));
    assert_eq!(unknown.status(), StatusCode::NOT_FOUND);
    assert_eq!(unknown.code(), Some("task_not_found"));
}

#[test]
fn storage_failures_map_to_their_failure_class() {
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
