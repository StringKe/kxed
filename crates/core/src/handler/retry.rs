use super::call_failure::CallFailure;
use std::future::Future;
use std::num::NonZeroU32;
use std::time::Duration;

/// 按 [`FailureClass::can_retry`](crate::FailureClass::can_retry) 重发跨进程调用：`NotExecuted` 总是重发，`Indeterminate` 只在声明幂等时重发，
/// `Settled` 不重发。第 n 次失败后等 `backoff × n` 再发下一次。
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
            idempotent: false,
        }
    }

    #[must_use]
    pub const fn backoff(mut self, backoff: Duration) -> Self {
        self.backoff = backoff;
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
            tokio::time::sleep(self.backoff.saturating_mul(attempts)).await;
        }
    }
}

#[cfg(test)]
mod tests {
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
    async fn not_executed_failures_retry_until_success_with_linear_backoff() {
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
        assert_eq!(started.elapsed(), Duration::from_secs(1 + 2));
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
            let taken = || {
                crate::AppErr::new(crate::StatusCode::CONFLICT, "name is taken").with_code("taken")
            };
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
}
