use crate::storage::TaskStoreError;
use crate::{CronLookupError, TaskId, TaskSubmitError};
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
    assert!(!error.is_retryable());
    assert_eq!(error.commit_unknown_id(), Some(id));
    assert!(TaskSubmitError::ResultsFull.is_retryable());
    assert!(!TaskSubmitError::ResultsFull.may_have_executed());
    assert!(!TaskSubmitError::TooLarge.is_retryable());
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
