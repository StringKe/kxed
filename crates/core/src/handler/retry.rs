use super::call_failure::CallFailure;
use kxed_utils::retry::BackoffPolicy;
use std::collections::hash_map::RandomState;
use std::future::Future;
use std::hash::BuildHasher;
use std::num::NonZeroU32;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

const DEFAULT_MAX_BACKOFF: Duration = Duration::from_secs(30);
const GOLDEN_GAMMA: u64 = 0x9E37_79B9_7F4A_7C15;

/// 按 [`FailureClass::can_retry`](crate::FailureClass::can_retry) 重发跨进程调用：`NotExecuted` 总是重发，`Indeterminate` 只在声明幂等时重发，`Settled` 不重发。第 n 次失败后按带半程抖动的有界指数退避等待再发下一次。
/// ```
/// use kxed_core::{CallFailure, CallRetry, FailureClass};
/// use std::time::Duration;
///
/// #[derive(Debug)]
/// struct Busy;
/// impl std::fmt::Display for Busy {
///     fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
///         f.write_str("busy")
///     }
/// }
/// impl std::error::Error for Busy {}
/// impl CallFailure for Busy {
///     fn code(&self) -> &'static str { "busy" }
///     fn class(&self) -> FailureClass { FailureClass::NotExecuted }
/// }
///
/// # tokio::runtime::Builder::new_current_thread().enable_time().build().unwrap().block_on(async {
/// let mut calls = 0;
/// let value = CallRetry::new(3)
///     .backoff(Duration::from_millis(1))
///     .run(|| {
///         calls += 1;
///         let fail = calls < 3;
///         async move { if fail { Err(Busy) } else { Ok(calls) } }
///     })
///     .await
///     .expect("third attempt succeeds");
/// assert_eq!(value, 3);
/// # });
/// ```
#[derive(Debug, Clone, Copy)]
pub struct CallRetry {
    attempts: NonZeroU32,
    backoff: Duration,
    max_backoff: Option<Duration>,
    idempotent: bool,
}

/// `run_counted` 的结果连同实际发出的次数（含第一次）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Retried<T> {
    pub value: T,
    pub attempts: u32,
}

/// handler 里 `run_counted(..).await?` 直接返回最后一次的错误，与不重试时 `?` 的响应相同。
impl<E: Into<crate::AppErr>> From<Retried<E>> for crate::AppErr {
    fn from(failed: Retried<E>) -> Self {
        failed.value.into()
    }
}

impl CallRetry {
    /// `attempts` 是含第一次在内的总次数，`0` 按 `1` 处理。
    pub const fn new(attempts: u32) -> Self {
        Self {
            attempts: match NonZeroU32::new(attempts) {
                Some(attempts) => attempts,
                None => NonZeroU32::MIN,
            },
            backoff: Duration::ZERO,
            max_backoff: None,
            idempotent: false,
        }
    }

    #[must_use]
    pub const fn backoff(mut self, backoff: Duration) -> Self {
        self.backoff = backoff;
        self
    }

    /// 限制单次重试退避的上限时长；未设置时默认封顶为 `max(30s, backoff)`。
    #[must_use]
    pub const fn max_backoff(mut self, max_backoff: Duration) -> Self {
        self.max_backoff = Some(max_backoff);
        self
    }

    /// 声明调用重复执行不改变结果，`Indeterminate` 的失败也会重发。
    #[must_use]
    pub const fn idempotent(mut self) -> Self {
        self.idempotent = true;
        self
    }

    /// 返回成功的值或最后一次的错误，错误类型与 `call` 相同，handler 里照常 `?`。
    pub async fn run<T, E, F, Fut>(&self, call: F) -> Result<T, E>
    where
        E: CallFailure,
        F: FnMut() -> Fut,
        Fut: Future<Output = Result<T, E>>,
    {
        self.run_counted(call)
            .await
            .map(|done| done.value)
            .map_err(|failed| failed.value)
    }

    /// 与 `run` 相同，另带回实际发出的次数，用于响应或指标里报告重发了几次。
    pub async fn run_counted<T, E, F, Fut>(&self, mut call: F) -> Result<Retried<T>, Retried<E>>
    where
        E: CallFailure,
        F: FnMut() -> Fut,
        Fut: Future<Output = Result<T, E>>,
    {
        let mut attempts = 0;
        let mut entropy = None;
        loop {
            attempts += 1;
            let error = match call().await {
                Ok(value) => return Ok(Retried { value, attempts }),
                Err(error) => error,
            };
            if !error.class().can_retry(self.idempotent) || attempts >= self.attempts.get() {
                return Err(Retried {
                    value: error,
                    attempts,
                });
            }
            let wait = if self.backoff.is_zero() {
                Duration::ZERO
            } else {
                let seed = *entropy.get_or_insert_with(next_entropy);
                self.delay_for(attempts, seed)
            };
            tokio::time::sleep(wait).await;
        }
    }

    fn effective_bounds(&self) -> (Duration, Duration) {
        match self.max_backoff {
            Some(limit) => (self.backoff.min(limit), limit),
            None => (self.backoff, DEFAULT_MAX_BACKOFF.max(self.backoff)),
        }
    }

    fn delay_for(&self, attempt: u32, entropy: u64) -> Duration {
        let (initial, max) = self.effective_bounds();
        if initial.is_zero() || max.is_zero() {
            return Duration::ZERO;
        }
        let base = BackoffPolicy::new(initial, max)
            .raw_delay(attempt.saturating_sub(1))
            .min(max);
        half_jitter(base, entropy, attempt)
    }
}

fn next_entropy() -> u64 {
    static SEED: OnceLock<u64> = OnceLock::new();
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let seed = *SEED.get_or_init(|| RandomState::new().hash_one(0u64));
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let mut z = seq.wrapping_mul(GOLDEN_GAMMA).wrapping_add(GOLDEN_GAMMA);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    seed ^ (z ^ (z >> 31))
}

fn half_jitter(base: Duration, entropy: u64, attempt: u32) -> Duration {
    if base.is_zero() {
        return Duration::ZERO;
    }
    let mix = entropy.rotate_left(attempt % 64) ^ u64::from(attempt);
    let nanos = u64::try_from(base.as_nanos()).unwrap_or(u64::MAX);
    let half = nanos / 2;
    Duration::from_nanos(nanos - half + mix % (half + 1))
}

#[cfg(test)]
#[path = "retry_tests.rs"]
mod retry_tests;
