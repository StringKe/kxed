use super::{RetryPolicy, RetryableFailure, TaskOptions, TaskOptionsError, MAX_RETRY_BACKOFF};
use crate::{IdempotencyKey, TaskId};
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
fn selecting_failures_keeps_the_exponential_flag() {
    let retry = RetryPolicy::exponential(3, Duration::from_millis(10))
        .with_retryable_failures(&[RetryableFailure::Business]);
    assert!(retry.is_exponential());
    assert!(retry.retries(RetryableFailure::Business));
    assert!(!retry.retries(RetryableFailure::NotExecuted));
}

#[test]
fn fixed_retries_only_attempts_that_did_not_run() {
    let retry = RetryPolicy::fixed(3, Duration::ZERO);
    assert!(retry.retries(RetryableFailure::NotExecuted));
    for failure in [
        RetryableFailure::Business,
        RetryableFailure::AttemptTimeout,
        RetryableFailure::Panic,
        RetryableFailure::Codec,
        RetryableFailure::Indeterminate,
    ] {
        assert!(!retry.retries(failure), "{failure:?}");
    }
}

#[test]
fn the_at_least_once_set_retries_everything_but_codec() {
    let retry = RetryPolicy::exponential(10, Duration::from_millis(500))
        .with_retryable_failures(RetryableFailure::AT_LEAST_ONCE);
    assert!(retry.is_exponential());
    for failure in [
        RetryableFailure::NotExecuted,
        RetryableFailure::Indeterminate,
        RetryableFailure::AttemptTimeout,
        RetryableFailure::Business,
        RetryableFailure::Panic,
    ] {
        assert!(retry.retries(failure), "{failure:?}");
    }
    assert!(!retry.retries(RetryableFailure::Codec));
    let unkeyed = TaskOptions::default().with_retry(retry);
    assert_eq!(
        unkeyed.validate(),
        Err(TaskOptionsError::RetryRequiresIdempotency)
    );
}

#[test]
fn only_failures_that_may_have_run_require_an_idempotency_key() {
    let not_executed = TaskOptions::default().with_retry(RetryPolicy::fixed(3, Duration::ZERO));
    assert_eq!(not_executed.validate(), Ok(()));
    let business = RetryPolicy::fixed(3, Duration::ZERO)
        .with_retryable_failures(&[RetryableFailure::NotExecuted, RetryableFailure::Business]);
    let unkeyed = TaskOptions::default().with_retry(business);
    assert_eq!(
        unkeyed.validate(),
        Err(TaskOptionsError::RetryRequiresIdempotency)
    );
    let keyed = unkeyed.with_idempotency_key(IdempotencyKey::new("k").unwrap());
    assert_eq!(keyed.validate(), Ok(()));
}

#[test]
fn the_result_limit_builder_is_checked_like_the_other_builders() {
    let tightened = TaskOptions::default().with_max_result(128);
    assert_eq!(tightened.max_encoded_result_bytes(), Some(128));
    assert_eq!(tightened.validate(), Ok(()));
    assert_eq!(TaskOptions::default().max_encoded_result_bytes(), None);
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
    assert_eq!(
        reported(RetryPolicy::fixed(2, Duration::ZERO).with_retryable_failures(&[])),
        Err(TaskOptionsError::EmptyRetryableFailures)
    );
    assert_eq!(
        reported(RetryPolicy::fixed(1, Duration::ZERO).with_retryable_failures(&[])),
        Ok(())
    );
}

fn legacy_digest(options: &TaskOptions) -> blake3::Hash {
    let mut hasher = blake3::Hasher::new_derive_key("kxed.task.cron.schedule-id.options.v1");
    hasher.update(&[0]);
    let retry = options.retry();
    hasher.update(&retry.max_attempts().to_be_bytes());
    hasher.update(&retry.backoff().as_nanos().to_be_bytes());
    hasher.update(&[0]);
    hasher.update(&[
        retry.retries(RetryableFailure::Business) as u8,
        retry.retries(RetryableFailure::AttemptTimeout) as u8,
        retry.retries(RetryableFailure::Panic) as u8,
        retry.retries(RetryableFailure::Codec) as u8,
    ]);
    hasher.update(&[0]);
    hasher.update(&(options.result_limit() as u64).to_be_bytes());
    hasher.finalize()
}

#[test]
fn cron_identity_of_existing_retry_policies_is_unchanged() {
    let legacy = RetryPolicy::fixed(3, Duration::from_secs(1)).with_retryable_failures(&[
        RetryableFailure::Business,
        RetryableFailure::AttemptTimeout,
        RetryableFailure::Panic,
        RetryableFailure::Codec,
    ]);
    for options in [
        TaskOptions::default().with_max_result(128),
        TaskOptions::default()
            .with_max_result(128)
            .with_retry(legacy),
    ] {
        assert_eq!(options.cron_identity_digest(), legacy_digest(&options));
        assert_eq!(
            options.cron_identity_digest(),
            options.cron_identity_digest()
        );
    }
    let extended = TaskOptions::default().with_max_result(128).with_retry(
        legacy
            .with_retryable_failures(&[RetryableFailure::Business, RetryableFailure::NotExecuted]),
    );
    assert_ne!(extended.cron_identity_digest(), legacy_digest(&extended));
}
