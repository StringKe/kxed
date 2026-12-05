use crate::task::{RetryPolicy, TaskId, MAX_RETRY_BACKOFF};
use std::time::Duration;

/// INV-30 反例：公开构造函数 `RetryPolicy::fixed` 允许任意 `Duration`，
/// 传入 `Duration::MAX` 时 `RetryPolicy::delay` 在叠加 25% 抖动处发生 `Duration` 加法溢出并 panic。
#[test]
#[should_panic(expected = "overflow when adding durations")]
fn inv30_poc_unvalidated_fixed_duration_max_delay_panics() {
    let policy = RetryPolicy::fixed(2, Duration::MAX);
    let _ = policy.delay(TaskId::from_bytes([1; 16]), 1);
}

/// INV-30 有界验证：在通过提交校验的退避范围 `backoff <= MAX_RETRY_BACKOFF` 内，
/// 任意 `attempt`（含 `0`、`63`、`64`、`u32::MAX`）均不溢出，且总等待恒不超过 `1.25 × MAX_RETRY_BACKOFF`。
#[test]
fn inv30_bmc_validated_exponential_delay_never_overflows_and_respects_cap() {
    let id = TaskId::from_bytes([1; 16]);
    let max_with_jitter = MAX_RETRY_BACKOFF + MAX_RETRY_BACKOFF / 4;
    let backoffs = [
        Duration::ZERO,
        Duration::from_nanos(1),
        Duration::from_millis(500),
        Duration::from_secs(1800),
        MAX_RETRY_BACKOFF,
    ];
    let attempts = [0, 1, 2, 16, 62, 63, 64, 1000, u32::MAX];

    for backoff in backoffs {
        let exp = RetryPolicy::exponential(16, backoff);
        let fixed = RetryPolicy::fixed(16, backoff);
        for attempt in attempts {
            let d_exp = exp.delay(id, attempt);
            let d_fix = fixed.delay(id, attempt);
            assert!(d_exp <= max_with_jitter, "exp delay exceeded cap");
            assert!(d_fix <= max_with_jitter, "fixed delay exceeded cap");
            if backoff.is_zero() {
                assert_eq!(d_exp, Duration::ZERO);
                assert_eq!(d_fix, Duration::ZERO);
            } else {
                assert!(d_fix >= backoff);
            }
        }
    }
}
