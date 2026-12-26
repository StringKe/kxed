use super::{AppErr, Failure};
use crate::http::StatusCode;
use crate::{CallFailure, FailureClass};
use kxed_utils::log_gate::KeyedLogWindow;
use std::sync::LazyLock;
use std::time::Instant;

impl AppErr {
    /// 副作用已提交之后再失败时调用：503（确定未执行）改成 500 `Indeterminate`，去掉 `Retry-After`，保留文案、code 与 detail；其他分类原样返回。调用方因此不会按「确定未执行」自动重发。
    /// ```
    /// use kxed_core::http::StatusCode;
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

/// `.after_side_effect()` 的错误：按 [`AppErr::after_side_effect`] 改写过的 [`AppErr`]，分类不会是 `NotExecuted`。
/// 错误类型是 `AppErr` 时 `?` 直接转回它；`#[derive(CallFailure)]` 枚举给一个 `class = indeterminate` 的变体加上 `after_side_effect` 标注后，`?` 同样转成那个变体。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SideEffectFailure(AppErr);

impl SideEffectFailure {
    /// 改写后的错误，文案、code 与 detail 与原错误相同。
    pub fn app_err(&self) -> &AppErr {
        &self.0
    }

    /// 单元变体收不下原错误：丢弃前按状态码限频写一条 `warn`，排查时仍看得到副作用之后失败的原因。
    #[doc(hidden)]
    pub fn __discard(self) {
        let status = self.0.status().as_u16();
        if let Some(suppressed) = DISCARDED.admit(status, Instant::now()) {
            tracing::warn!(error = %self.0, code = ?self.0.code(), status, suppressed, "error after a side effect");
        }
    }
}

static DISCARDED: LazyLock<KeyedLogWindow<u16>> = LazyLock::new(KeyedLogWindow::default_window);

impl From<SideEffectFailure> for AppErr {
    fn from(failure: SideEffectFailure) -> Self {
        failure.0
    }
}

impl std::fmt::Display for SideEffectFailure {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Display::fmt(&self.0, formatter)
    }
}

impl std::error::Error for SideEffectFailure {}

impl CallFailure for SideEffectFailure {
    fn code(&self) -> &'static str {
        CallFailure::code(&self.0)
    }

    fn error_code(&self) -> &str {
        CallFailure::error_code(&self.0)
    }

    fn class(&self) -> FailureClass {
        CallFailure::class(&self.0)
    }

    fn may_have_executed(&self) -> bool {
        CallFailure::may_have_executed(&self.0)
    }
}

/// 与 `AppErr` 同一种 wire 形状；读回时再改写一次，`NotExecuted` 不会经反序列化混进来。
impl serde::Serialize for SideEffectFailure {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serde::Serialize::serialize(&self.0, serializer)
    }
}

impl<'de> serde::Deserialize<'de> for SideEffectFailure {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let error = <AppErr as serde::Deserialize>::deserialize(deserializer)?;
        Ok(Self(error.after_side_effect()))
    }
}

/// 在副作用之后的 `?` 前调用 `.after_side_effect()`：先转成 [`AppErr`]，再按 [`AppErr::after_side_effect`] 改写，产出的 [`SideEffectFailure`] 经 `?` 转回 `AppErr` 或枚举里标注 `after_side_effect` 的变体。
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
    fn after_side_effect(self) -> Result<T, SideEffectFailure>;
}

impl<T, E: Into<AppErr>> AfterSideEffect<T> for Result<T, E> {
    fn after_side_effect(self) -> Result<T, SideEffectFailure> {
        self.map_err(|error| SideEffectFailure(error.into().after_side_effect()))
    }
}
