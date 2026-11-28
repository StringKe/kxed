use super::super::{RetryPolicy, TaskOptions};
use crate::task::{TaskMode, TaskSpec};
use kxed_core::FailureClass;
use std::time::Duration;

#[derive(serde::Serialize, serde::Deserialize)]
struct Receipt;

impl TaskSpec for Receipt {
    type Output = ();
    type Error = String;
    const KEY: u64 = 1;
    const NAME: &'static str = "tests::Receipt";
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 64;
    const RETRY: RetryPolicy = RetryPolicy::at_least_once();
}

#[test]
fn at_least_once_is_the_durable_event_policy() {
    let policy = RetryPolicy::at_least_once();
    assert_eq!(policy.max_attempts(), 10);
    assert_eq!(policy.backoff(), Duration::from_millis(500));
    assert!(policy.is_exponential());
    assert!(policy.is_idempotent());
    assert!(policy.retries_after(FailureClass::NotExecuted, 0));
    assert!(policy.retries_after(FailureClass::Indeterminate, 0));
    assert!(!policy.retries_after(FailureClass::Settled, 0));
}

#[test]
fn a_submission_without_retry_follows_the_declaration_and_needs_no_key() {
    let resolved = TaskOptions::default()
        .resolve_for::<Receipt>()
        .expect("resolve");
    assert_eq!(resolved.retry(), RetryPolicy::at_least_once());
    assert_eq!(resolved.validate(), Ok(()));
    assert_eq!(TaskOptions::default().validate_for::<Receipt>(), Ok(()));
}

#[test]
fn an_explicit_retry_overrides_the_declaration() {
    let options = TaskOptions::default().with_retry(RetryPolicy::none());
    assert_eq!(options.validate_for::<Receipt>(), Ok(()));
    let resolved = options.resolve_for::<Receipt>().expect("resolve");
    assert_eq!(resolved.retry(), RetryPolicy::none());

    let fixed = RetryPolicy::fixed(3, Duration::from_millis(10));
    let resolved = TaskOptions::default()
        .with_retry(fixed)
        .resolve_for::<Receipt>()
        .expect("resolve");
    assert_eq!(resolved.retry(), fixed);
}

#[test]
fn a_cron_template_takes_the_declared_retry() {
    let resolved = TaskOptions::default()
        .validate_cron_for::<Receipt>()
        .expect("cron options need no key");
    assert_eq!(resolved.retry(), RetryPolicy::at_least_once());
}
