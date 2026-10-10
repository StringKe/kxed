use super::{AppErr, Failure};
use crate::FailureClass;
use axum::http::StatusCode;

impl AppErr {
    /// 副作用已提交之后再失败时调用：503（确定未执行）改成 500 `Indeterminate`，去掉 `Retry-After`，
    /// 保留文案、code 与 detail；其他分类原样返回。调用方因此不会按「确定未执行」自动重发。
    /// ```
    /// use axum::http::StatusCode;
    /// use kxed_core::{AppErr, CallFailure, FailureClass};
    ///
    /// let busy = AppErr::new(StatusCode::SERVICE_UNAVAILABLE, "busy").with_code("event_busy");
    /// let error = busy.after_side_effect();
    /// assert_eq!(error.status(), StatusCode::INTERNAL_SERVER_ERROR);
    /// assert_eq!(error.class(), FailureClass::Indeterminate);
    /// assert!(error.may_have_executed());
    /// assert_eq!(error.code(), Some("event_busy"));
    /// assert_eq!(error.retry_after(), None);
    /// ```
    #[must_use]
    pub fn after_side_effect(mut self) -> Self {
        if crate::CallFailure::class(&self) != FailureClass::NotExecuted {
            return self;
        }
        self.status = StatusCode::INTERNAL_SERVER_ERROR;
        self.retry_after_secs = None;
        self.failure = Some(Failure {
            class: FailureClass::Indeterminate,
            executed: true,
        });
        self
    }
}

/// 在副作用之后的 `?` 前调用 `.after_side_effect()`：先转成 [`AppErr`]，再按 [`AppErr::after_side_effect`] 改写。
/// ```
/// use kxed_core::{AfterSideEffect, AppErr};
///
/// fn notify() -> Result<(), std::io::Error> {
///     Ok(())
/// }
///
/// fn place_order() -> Result<(), AppErr> {
///     // 订单已写入，之后的失败不能让客户端按「确定未执行」重发。
///     notify().after_side_effect()?;
///     Ok(())
/// }
/// # place_order().unwrap();
/// ```
pub trait AfterSideEffect<T> {
    fn after_side_effect(self) -> Result<T, AppErr>;
}

impl<T, E: Into<AppErr>> AfterSideEffect<T> for Result<T, E> {
    fn after_side_effect(self) -> Result<T, AppErr> {
        self.map_err(|error| error.into().after_side_effect())
    }
}
