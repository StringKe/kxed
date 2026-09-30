use super::RetryPolicy;
use crate::TaskId;
use std::time::Duration;

fn id(seed: u8) -> TaskId {
    TaskId::from_bytes([seed; 16])
}

#[test]
fn the_delay_never_shortens_the_backoff_and_adds_at_most_a_quarter() {
    let backoff = Duration::from_secs(4);
    let retry = RetryPolicy::fixed(3, backoff).unwrap();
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
    let retry = RetryPolicy::fixed(3, Duration::from_secs(4)).unwrap();
    assert_eq!(retry.delay(id(9), 1), retry.delay(id(9), 1));
}

#[test]
fn tasks_failing_together_do_not_retry_at_the_same_instant() {
    let retry = RetryPolicy::fixed(3, Duration::from_secs(4)).unwrap();
    let delays = (0..=255)
        .map(|seed| retry.delay(id(seed), 1))
        .collect::<std::collections::HashSet<_>>();
    assert!(delays.len() > 200, "{} distinct delays", delays.len());
}

#[test]
fn a_zero_backoff_stays_zero() {
    let retry = RetryPolicy::fixed(2, Duration::ZERO).unwrap();
    assert_eq!(retry.delay(id(1), 1), Duration::ZERO);
}
