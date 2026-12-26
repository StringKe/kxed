mod body;
mod command;
#[cfg(feature = "sea-orm")]
pub mod database;
mod format;
mod internal;
mod openapi;
mod response;
mod side_effect;
mod status;
#[cfg(test)]
mod tests;
mod wire;

pub use body::{ErrorBody, FailureBody, ViolationBody};
pub use command::{AppErrOrigin, CommandExit};
pub use format::{
    ErrorFormatCtx, ErrorFormatter, ErrorSurface, OperationId, SharedErrorFormatter,
    apply_http_error_formatter, apply_scoped_http_error_formatter, resolve_operation_id,
};
pub use response::AppErrCode;
#[doc(hidden)]
pub use response::error_body;
pub use side_effect::{AfterSideEffect, SideEffectFailure};

use super::{CallFailure, FailureClass, FieldViolation};
use crate::Reject;
use crate::http::StatusCode;
use kxed_utils::log_gate::KeyedLogWindow;
use std::borrow::Cow;
use std::io::ErrorKind;
use std::mem::{Discriminant, discriminant};
use std::sync::LazyLock;
use std::time::{Duration, Instant};

/// HTTP/application error。Fabric overload 会映射为 HTTP 503，不会在应用代码中混合这两个错误域。所有传输上的载荷都是 [`ErrorBody`]，HTTP 响应体是它的 JSON。
/// ```
/// use kxed_core::http::StatusCode;
/// use kxed_core::AppErr;
///
/// let error = AppErr::new(StatusCode::CONFLICT, "order is already paid")
///     .with_code("order_paid")
///     .with_detail("order_id", "o-42");
/// assert_eq!(error.status(), StatusCode::CONFLICT);
/// assert_eq!(error.code(), Some("order_paid"));
/// assert_eq!(error.detail("order_id"), Some("o-42"));
/// assert_eq!(error.to_string(), "order is already paid");
/// ```
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppErr {
    message: String,
    status: StatusCode,
    code: Option<Cow<'static, str>>,
    retry_after_secs: Option<u32>,
    details: Vec<(Cow<'static, str>, String)>,
    fields: Option<Box<FieldErrors>>,
    failure: Option<Failure>,
    command: command::CommandFacts,
}

/// 只有校验失败带字段错误；装箱让 `AppErr` 留在 clippy `result_large_err` 的 128 字节以内。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct FieldErrors {
    fields: Vec<(String, String)>,
    violations: Vec<FieldViolation>,
}

/// 从 `CallFailure` 转来时记下的重发语义：500 本身分不出 panic 与确定性错误。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Failure {
    class: FailureClass,
    executed: bool,
}

impl Failure {
    /// 与 [`super::call_failure_status`] 同一组约束：只有 `NotExecuted` 是 503，且它不会已执行。
    fn fits(self, status: StatusCode) -> bool {
        let retryable = self.class == FailureClass::NotExecuted;
        retryable == (status == StatusCode::SERVICE_UNAVAILABLE) && !(retryable && self.executed)
    }
}

impl AppErr {
    pub fn new(status: StatusCode, message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            status,
            code: None,
            retry_after_secs: None,
            details: Vec::new(),
            fields: None,
            failure: None,
            command: command::CommandFacts::default(),
        }
    }

    /// 记下 `failure` 的 `class()` 与 `may_have_executed()`，此后 `CallFailure for AppErr` 用它们而不按状态码推导，跨进程传输时一并保留。
    /// 分类与状态码矛盾（只有 `NotExecuted` 是 503）时不记录，debug 构建 panic。
    #[must_use]
    pub fn with_failure(mut self, failure: &dyn CallFailure) -> Self {
        let failure = Failure {
            class: failure.class(),
            executed: failure.may_have_executed(),
        };
        debug_assert!(
            failure.fits(self.status),
            "{failure:?} contradicts status {}",
            self.status
        );
        self.failure = failure.fits(self.status).then_some(failure);
        self
    }

    /// 字段级校验错误，JSON 响应体按字段聚合为 `fields: {field: [message, ..]}`；同一字段可多次调用。
    #[must_use]
    pub fn with_field_error(
        mut self,
        field: impl Into<String>,
        message: impl Into<String>,
    ) -> Self {
        self.fields
            .get_or_insert_default()
            .fields
            .push((field.into(), message.into()));
        self
    }

    /// 按添加顺序返回 `(field, message)`。
    pub fn field_errors(&self) -> &[(String, String)] {
        self.fields.as_deref().map_or(&[], |errors| &errors.fields)
    }

    /// 带规则 code 与参数的字段错误：文案同时进 `fields`，整条进响应体的 `violations` 数组。
    #[must_use]
    pub fn with_violation(mut self, violation: FieldViolation) -> Self {
        let errors = self.fields.get_or_insert_default();
        errors
            .fields
            .push((violation.field().to_owned(), violation.message().to_owned()));
        errors.violations.push(violation);
        self
    }

    pub fn violations(&self) -> &[FieldViolation] {
        self.fields
            .as_deref()
            .map_or(&[], |errors| &errors.violations)
    }

    /// 机器可读的错误码，写进 JSON 响应的 `error` 字段；只用 `[a-z0-9_]`。
    #[must_use]
    pub fn with_code(mut self, code: impl Into<Cow<'static, str>>) -> Self {
        let code = code.into();
        debug_assert!(
            is_code(&code),
            "AppErr code {code:?} must be non-empty [a-z0-9_]"
        );
        self.code = Some(code);
        self
    }

    /// 写进 `Retry-After` 响应头，向上取整到秒，至少 1 秒；任何状态码都会输出。
    #[must_use]
    pub fn with_retry_after(mut self, after: Duration) -> Self {
        let whole = after
            .as_secs()
            .saturating_add(u64::from(after.subsec_nanos() > 0));
        self.retry_after_secs = Some(u32::try_from(whole.max(1)).unwrap_or(u32::MAX));
        self
    }

    /// 错误载荷 `details` 对象里的附加字段；同 key 再次设置时覆盖。
    #[must_use]
    pub fn with_detail(mut self, key: &'static str, value: impl Into<String>) -> Self {
        let value = value.into();
        match self
            .details
            .iter_mut()
            .find(|(existing, _)| *existing == key)
        {
            Some(entry) => entry.1 = value,
            None => self.details.push((Cow::Borrowed(key), value)),
        }
        self
    }

    pub fn status(&self) -> StatusCode {
        self.status
    }

    /// 响应 JSON `error` 字段的值，含动态 `String` 与 wire 解码的 code；没有 code 时为 `None`，响应不带该字段。
    /// 与 [`CallFailure::code`]（低基数 `'static` 指标分类）不同，报告与过滤匹配请走 [`CallFailure::error_code`]。
    pub fn code(&self) -> Option<&str> {
        self.code.as_deref()
    }

    pub fn retry_after(&self) -> Option<Duration> {
        self.retry_after_secs
            .map(|secs| Duration::from_secs(u64::from(secs)))
    }

    pub fn detail(&self, key: &str) -> Option<&str> {
        self.details
            .iter()
            .find(|(existing, _)| *existing == key)
            .map(|(_, value)| value.as_str())
    }

    /// 按添加顺序返回全部 `with_detail` 附加字段，供 gRPC 等不经 JSON 响应体的出口转发。
    pub fn details(&self) -> impl Iterator<Item = (&str, &str)> {
        self.details
            .iter()
            .map(|(key, value)| (key.as_ref(), value.as_str()))
    }
}

pub(super) fn is_code(code: &str) -> bool {
    !code.is_empty()
        && code
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
}

impl std::fmt::Display for AppErr {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for AppErr {}

/// 没有 `'static` code 的 `AppErr`（未设置，或从 wire 解码）共用的 code。
const UNCODED: &str = "app_error";

/// 经 [`AppErr::with_failure`] 记下的分类优先；没有时按 [`FailureClass::of_status`]。
/// 500 分不出确定性错误与已提交副作用后的瞬时故障，所以 `AppErr::internal` 是 `Indeterminate`，`AppErr::wiring` 与 `AppErr::invariant` 是 `Settled`。
impl CallFailure for AppErr {
    fn code(&self) -> &'static str {
        match self.code {
            Some(Cow::Borrowed(code)) => code,
            _ => UNCODED,
        }
    }

    fn error_code(&self) -> &str {
        self.code.as_deref().unwrap_or(UNCODED)
    }

    fn class(&self) -> FailureClass {
        self.failure.map_or_else(
            || FailureClass::of_status(self.status),
            |failure| failure.class,
        )
    }

    fn may_have_executed(&self) -> bool {
        self.failure.map_or_else(
            || self.class() == FailureClass::Indeterminate,
            |failure| failure.executed,
        )
    }
}

/// 字符串多半来自 `error.to_string()`，可能带路径、地址或 SQL，按 [`AppErr::internal`] 处理。
impl From<String> for AppErr {
    #[track_caller]
    fn from(value: String) -> Self {
        Self::internal(value)
    }
}

impl From<&str> for AppErr {
    #[track_caller]
    fn from(value: &str) -> Self {
        Self::internal(value)
    }
}

const INTERNAL_MESSAGE: &str = "internal error";

static IO_ERRORS: LazyLock<KeyedLogWindow<ErrorKind>> =
    LazyLock::new(KeyedLogWindow::default_window);
static CONFIG_ERRORS: LazyLock<KeyedLogWindow<Discriminant<crate::ConfigError>>> =
    LazyLock::new(KeyedLogWindow::default_window);

impl From<std::io::Error> for AppErr {
    #[track_caller]
    fn from(value: std::io::Error) -> Self {
        // io 错误文本可能含路径、地址与 os errno，只写日志，不进入响应体。
        if let Some(suppressed) = IO_ERRORS.admit(value.kind(), Instant::now()) {
            tracing::error!(error = %value, kind = ?value.kind(), suppressed, "handler io error");
        }
        Self::hidden(value.to_string())
    }
}

/// 配置在启动期一次装入、运行期不重载，重试读到同一份配置：与 [`AppErr::wiring`] 一样是未执行的 `Settled`。
impl From<crate::ConfigError> for AppErr {
    #[track_caller]
    fn from(value: crate::ConfigError) -> Self {
        // 配置诊断带来源文件路径与键名，只写日志，不进入响应体。
        if let Some(suppressed) = CONFIG_ERRORS.admit(discriminant(&value), Instant::now()) {
            tracing::error!(error = %value, suppressed, "handler configuration error");
        }
        Self::hidden(value.to_string())
            .settled(false)
            .with_command_exit(CommandExit::Config)
    }
}

impl From<Reject> for AppErr {
    fn from(value: Reject) -> Self {
        let permanent = match value {
            Reject::NoRoute => StatusCode::NOT_FOUND,
            Reject::TooLarge => StatusCode::PAYLOAD_TOO_LARGE,
            Reject::Busy | Reject::Closed | Reject::PeerDead | Reject::Encode => {
                StatusCode::INTERNAL_SERVER_ERROR
            }
        };
        super::call_failure_error_of(&value, permanent)
    }
}
