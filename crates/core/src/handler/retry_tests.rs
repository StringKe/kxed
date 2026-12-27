use super::*;
use crate::FailureClass;
use std::cell::Cell;

#[derive(Debug)]
struct Failed(FailureClass);

impl std::fmt::Display for Failed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:?}", self.0)
    }
}

impl std::error::Error for Failed {}

impl CallFailure for Failed {
    fn code(&self) -> &'static str {
        "failed"
    }

    fn class(&self) -> FailureClass {
        self.0
    }
}

/// 前 `failures` 次以 `class` 失败，之后成功；返回调用次数计数器。
fn flaky(
    class: FailureClass,
    failures: u32,
    calls: &Cell<u32>,
) -> impl FnMut() -> std::future::Ready<Result<u32, Failed>> + '_ {
    move || {
        calls.set(calls.get() + 1);
        let call = calls.get();
        std::future::ready(if call <= failures {
            Err(Failed(class))
        } else {
            Ok(call)
        })
    }
}

#[tokio::test(start_paused = true)]
async fn not_executed_failures_retry_until_success_with_bounded_jittered_backoff() {
    const MIN_TWO_RETRY_WAIT: Duration = Duration::from_millis(1_500);
    const MAX_TWO_RETRY_WAIT: Duration = Duration::from_secs(3);

    let calls = Cell::new(0);
    let started = tokio::time::Instant::now();
    let retried = CallRetry::new(5)
        .backoff(Duration::from_secs(1))
        .run_counted(flaky(FailureClass::NotExecuted, 2, &calls))
        .await;
    assert_eq!(
        retried.ok(),
        Some(Retried {
            value: 3,
            attempts: 3
        })
    );
    let elapsed = started.elapsed();
    assert!(
        elapsed >= MIN_TWO_RETRY_WAIT && elapsed <= MAX_TWO_RETRY_WAIT,
        "expected jittered exponential backoff in [{MIN_TWO_RETRY_WAIT:?}, {MAX_TWO_RETRY_WAIT:?}], got {elapsed:?}"
    );
}

#[test]
fn backoff_grows_exponentially_with_cap_and_half_jitter() {
    let ms = Duration::from_millis;
    let retry = CallRetry::new(10).backoff(ms(100)).max_backoff(ms(500));
    for entropy in [0, 1, 7, 0xDEAD_BEEF_CAFE_BABE, u64::MAX] {
        for (index, cap_ms) in [100, 200, 400, 500, 500].into_iter().enumerate() {
            let attempt = (index as u32) + 1;
            let waited = retry.delay_for(attempt, entropy);
            assert!(
                waited >= ms(cap_ms / 2) && waited <= ms(cap_ms),
                "attempt={attempt} waited={waited:?} cap={cap_ms}ms"
            );
        }
        let saturated = retry.delay_for(u32::MAX, entropy);
        assert!(saturated >= ms(250) && saturated <= ms(500));
    }

    let clamped = CallRetry::new(4)
        .backoff(Duration::from_secs(2))
        .max_backoff(ms(300));
    for attempt in 1..=4 {
        let waited = clamped.delay_for(attempt, 42);
        assert!(waited >= ms(150) && waited <= ms(300));
    }

    let default_capped = CallRetry::new(20).backoff(Duration::from_secs(1));
    assert!(default_capped.delay_for(10, 99) <= DEFAULT_MAX_BACKOFF);
    let large = CallRetry::new(5)
        .backoff(Duration::from_secs(60))
        .delay_for(3, 99);
    assert!(large >= Duration::from_secs(30) && large <= Duration::from_secs(60));

    assert_eq!(CallRetry::new(3).delay_for(1, 99), Duration::ZERO);
    assert_eq!(
        CallRetry::new(3)
            .backoff(ms(100))
            .max_backoff(Duration::ZERO)
            .delay_for(1, 99),
        Duration::ZERO
    );
}

#[test]
fn concurrent_retries_spread_delays_with_jitter() {
    let retry = CallRetry::new(5)
        .backoff(Duration::from_secs(1))
        .max_backoff(Duration::from_secs(8));
    let samples: std::collections::HashSet<Duration> = (0..32)
        .map(|_| retry.delay_for(2, next_entropy()))
        .collect();
    assert!(
        samples.len() > 1,
        "jitter must spread retry delays across callers"
    );
    assert!(
        samples
            .iter()
            .all(|&d| d >= Duration::from_secs(1) && d <= Duration::from_secs(2))
    );
}

#[tokio::test(start_paused = true)]
async fn indeterminate_failures_retry_only_when_idempotent() {
    let calls = Cell::new(0);
    let once = CallRetry::new(3)
        .run_counted(flaky(FailureClass::Indeterminate, 1, &calls))
        .await;
    let error = once.expect_err("a non-idempotent call is not resent");
    assert_eq!(
        (error.value.0, error.attempts, calls.get()),
        (FailureClass::Indeterminate, 1, 1)
    );

    let calls = Cell::new(0);
    let resent = CallRetry::new(3)
        .idempotent()
        .run_counted(flaky(FailureClass::Indeterminate, 1, &calls))
        .await;
    assert_eq!(
        resent.ok(),
        Some(Retried {
            value: 2,
            attempts: 2
        })
    );
}

#[tokio::test(start_paused = true)]
async fn settled_failures_are_never_resent() {
    let calls = Cell::new(0);
    let settled = CallRetry::new(3)
        .idempotent()
        .run_counted(flaky(FailureClass::Settled, 5, &calls))
        .await;
    assert_eq!(settled.expect_err("settled").attempts, 1);
    assert_eq!(calls.get(), 1);
}

#[tokio::test(start_paused = true)]
async fn exhausted_attempts_return_the_last_error_and_the_count() {
    let calls = Cell::new(0);
    let exhausted = CallRetry::new(3)
        .run_counted(flaky(FailureClass::NotExecuted, 10, &calls))
        .await;
    let error = exhausted.expect_err("every attempt failed");
    assert_eq!(
        (error.value.0, error.attempts, calls.get()),
        (FailureClass::NotExecuted, 3, 3)
    );
    let zero = CallRetry::new(0)
        .run_counted(flaky(FailureClass::NotExecuted, 10, &Cell::new(0)))
        .await;
    assert_eq!(zero.expect_err("one attempt").attempts, 1);
}

#[tokio::test(start_paused = true)]
async fn a_failed_retry_propagates_the_last_error_with_question_mark() {
    async fn handler() -> Result<u32, crate::AppErr> {
        let taken =
            || crate::AppErr::new(crate::StatusCode::CONFLICT, "name is taken").with_code("taken");
        let counted = CallRetry::new(2)
            .run_counted(|| async { Err::<u32, _>(taken()) })
            .await?;
        Ok(counted.value)
    }
    let error = handler().await.unwrap_err();
    assert_eq!(error.status(), crate::StatusCode::CONFLICT);
    assert_eq!(error.code(), Some("taken"));
}

#[tokio::test(start_paused = true)]
async fn run_returns_the_value_and_keeps_the_callers_error_type() {
    async fn handler(calls: &Cell<u32>, failures: u32) -> Result<u32, Failed> {
        let value = CallRetry::new(3)
            .run(flaky(FailureClass::NotExecuted, failures, calls))
            .await?;
        Ok(value)
    }
    assert_eq!(handler(&Cell::new(0), 2).await.ok(), Some(3));
    let calls = Cell::new(0);
    let error = handler(&calls, 10).await.expect_err("every attempt failed");
    assert_eq!((error.0, calls.get()), (FailureClass::NotExecuted, 3));
}

#[test]
fn failure_classes_serialize_in_snake_case() {
    let encoded = serde_json::to_string(&[
        FailureClass::NotExecuted,
        FailureClass::Indeterminate,
        FailureClass::Settled,
    ])
    .expect("json");
    assert_eq!(encoded, r#"["not_executed","indeterminate","settled"]"#);
}
