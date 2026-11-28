use super::super::{RetryPolicy, TaskOptions, TaskOptionsError, MAX_RETRY_BACKOFF};
use crate::task::TaskId;
use kxed_core::FailureClass;
use std::time::Duration;

fn id(seed: u8) -> TaskId {
    TaskId::from_bytes([seed; 16])
}

#[test]
fn the_delay_never_shortens_the_backoff_and_adds_at_most_a_quarter() {
    let backoff = Duration::from_secs(4);
    let retry = RetryPolicy::fixed(3, backoff);
    for seed in 0..=255 {
        let delay = retry.delay(id(seed), 1);
        assert!(
            delay >= backoff && delay <= backoff + backoff / 4,
            "{delay:?}"
        );
    }
}

#[test]
fn the_same_task_and_attempt_always_wait_the_same_time() {
    let retry = RetryPolicy::fixed(3, Duration::from_secs(4));
    assert_eq!(retry.delay(id(9), 1), retry.delay(id(9), 1));
}

#[test]
fn tasks_failing_together_do_not_retry_at_the_same_instant() {
    let retry = RetryPolicy::fixed(3, Duration::from_secs(4));
    let delays = (0..=255)
        .map(|seed| retry.delay(id(seed), 1))
        .collect::<std::collections::HashSet<_>>();
    assert!(delays.len() > 200, "{} distinct delays", delays.len());
}

#[test]
fn a_zero_backoff_stays_zero() {
    let retry = RetryPolicy::fixed(2, Duration::ZERO);
    assert_eq!(retry.delay(id(1), 1), Duration::ZERO);
}

#[test]
fn exponential_backoff_doubles_per_attempt_and_stops_at_the_cap() {
    let initial = Duration::from_secs(1);
    let retry = RetryPolicy::exponential(16, initial);
    assert!(retry.is_exponential());
    assert!(!RetryPolicy::fixed(16, initial).is_exponential());
    for attempt in 1..=16u32 {
        let base = (initial * 2u32.pow(attempt - 1)).min(MAX_RETRY_BACKOFF);
        let delay = retry.delay(id(3), attempt);
        assert!(
            delay >= base && delay <= base + base / 4,
            "attempt {attempt}: {delay:?}"
        );
    }
}

#[test]
fn idempotent_keeps_the_exponential_flag() {
    let retry = RetryPolicy::exponential(3, Duration::from_millis(10)).idempotent();
    assert!(retry.is_exponential() && retry.is_idempotent());
    assert!(!RetryPolicy::exponential(3, Duration::ZERO).is_idempotent());
}

#[test]
fn the_default_tier_retries_only_attempts_that_did_not_run() {
    let retry = RetryPolicy::fixed(3, Duration::ZERO);
    assert!(retry.retries_after(FailureClass::NotExecuted, 0));
    assert!(!retry.retries_after(FailureClass::Indeterminate, 0));
    assert!(!retry.retries_after(FailureClass::Settled, 0));
}

#[test]
fn the_idempotent_tier_also_retries_unknown_outcomes_but_never_settled_ones() {
    let retry = RetryPolicy::fixed(3, Duration::ZERO).idempotent();
    assert!(retry.retries_after(FailureClass::NotExecuted, 0));
    assert!(retry.retries_after(FailureClass::Indeterminate, 1));
    assert!(!retry.retries_after(FailureClass::Indeterminate, 2));
    assert!(!retry.retries_after(FailureClass::Settled, 0));
    let unkeyed = TaskOptions::default().with_retry(retry);
    assert_eq!(unkeyed.validate(), Ok(()));
}

#[test]
fn the_result_limit_builder_is_checked_like_the_other_builders() {
    let tightened = TaskOptions::default().with_max_result(128);
    assert_eq!(tightened.result_limit(), 128);
    assert_eq!(tightened.validate(), Ok(()));
    assert_eq!(
        TaskOptions::default().with_max_result(63).validate(),
        Err(TaskOptionsError::InvalidResultLimit)
    );
}

#[test]
fn retry_policy_bounds_are_reported_by_validate_like_the_other_builders() {
    let reported = |retry: RetryPolicy| TaskOptions::default().with_retry(retry).validate();
    assert_eq!(
        reported(RetryPolicy::fixed(0, Duration::ZERO)),
        Err(TaskOptionsError::InvalidRetryAttempts)
    );
    assert_eq!(
        reported(RetryPolicy::exponential(17, Duration::ZERO)),
        Err(TaskOptionsError::InvalidRetryAttempts)
    );
    assert_eq!(
        reported(RetryPolicy::fixed(
            2,
            MAX_RETRY_BACKOFF + Duration::from_secs(1)
        )),
        Err(TaskOptionsError::RetryBackoffTooLarge)
    );
    assert_eq!(
        reported(RetryPolicy::fixed(2, Duration::ZERO).with_attempt_timeout(Duration::ZERO)),
        Err(TaskOptionsError::InvalidAttemptTimeout)
    );
}

#[test]
fn the_cron_options_digest_separates_the_retry_tier() {
    let base = TaskOptions::default().with_max_result(128);
    let fixed = base
        .clone()
        .with_retry(RetryPolicy::fixed(3, Duration::from_secs(1)));
    let idempotent = base
        .clone()
        .with_retry(RetryPolicy::fixed(3, Duration::from_secs(1)).idempotent());
    assert_eq!(fixed.cron_options_digest(), fixed.cron_options_digest());
    assert_ne!(
        fixed.cron_options_digest(),
        idempotent.cron_options_digest()
    );
    assert_ne!(base.cron_options_digest(), fixed.cron_options_digest());
}
