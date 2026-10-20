mod command;
#[cfg(feature = "sea-orm")]
pub mod database;
#[cfg(feature = "openapi")]
mod openapi;
mod response;
mod side_effect;
mod status;
#[cfg(test)]
mod tests;
mod wire;

pub use command::{AppErrOrigin, CommandExit};
pub use response::AppErrCode;
pub use side_effect::{AfterSideEffect, SideEffectFailure};

use super::log_gate::LogGate;
use super::{CallFailure, FailureClass, FieldViolation};
use crate::Reject;
use axum::http::StatusCode;
use std::borrow::Cow;
use std::io::ErrorKind;
use std::mem::{discriminant, Discriminant};
use std::panic::Location;
use std::sync::LazyLock;
use std::time::{Duration, Instant};

/// HTTP/application error。Fabric overload 会映射为 HTTP 503，不会在应用代码中混合
/// 这两个错误域。带 code、detail 或字段错误时响应体是 JSON，否则是纯文本 message。
/// ```
/// use axum::http::StatusCode;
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

    /// 500，响应体固定为 `internal error`；`detail` 只写 `error` 级日志（按调用点限频），命令进程经 [`Self::internal_cause`] 显示它。
    /// 要把文案发给客户端时写 `AppErr::new(StatusCode::INTERNAL_SERVER_ERROR, ..)`。
    #[track_caller]
    pub fn internal(detail: impl std::fmt::Display) -> Self {
        let caller = Location::caller();
        let detail = detail.to_string();
        if let Some(suppressed) = INTERNAL_ERRORS.admit(caller, Instant::now()) {
            tracing::error!(error = %detail, at = %caller, suppressed, "handler internal error");
        }
        Self::hidden(detail)
    }

    /// 接线错误（缺 plugin、缺登记、service 类型不对）：响应与日志同 [`Self::internal`]，但与请求内容无关、什么都没执行，
    /// 分类是 `Settled` 且未执行，幂等重试与 Fly 页面不会把它当成「可能已经生效」。
    #[track_caller]
    pub fn wiring(detail: impl std::fmt::Display) -> Self {
        let mut error = Self::internal(detail);
        error.failure = Some(Failure {
            class: FailureClass::Settled,
            executed: false,
        });
        error
    }

    /// 机器可读的错误码，写进 JSON 响应的 `error` 字段；只用 `[a-z0-9_]`。
    #[must_use]
    pub fn with_code(mut self, code: &'static str) -> Self {
        debug_assert!(
            is_code(code),
            "AppErr code {code:?} must be non-empty [a-z0-9_]"
        );
        self.code = Some(Cow::Borrowed(code));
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

    /// JSON 响应里与 `error`、`message` 平铺的附加字段；同 key 再次设置时覆盖。
    #[must_use]
    pub fn with_detail(mut self, key: &'static str, value: impl Into<String>) -> Self {
        debug_assert!(
            !is_reserved_key(key),
            "AppErr detail key {key:?} is reserved"
        );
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

    /// 响应 JSON `error` 字段的值，含从 wire 解码的 code；没有 code 时为 `None`，响应不带该字段。
    /// 与 [`CallFailure::code`] 不同：trait 方法只能返回 `'static` code，其余一律是 `app_error`。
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

fn is_code(code: &str) -> bool {
    !code.is_empty()
        && code
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
}

fn is_reserved_key(key: &str) -> bool {
    matches!(key, "error" | "message" | "fields" | "violations")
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
/// 500 分不出确定性错误与已提交副作用后的瞬时故障，所以 `AppErr::internal` 是 `Indeterminate`，`AppErr::wiring` 是 `Settled`。
impl CallFailure for AppErr {
    fn code(&self) -> &'static str {
        match self.code {
            Some(Cow::Borrowed(code)) => code,
            _ => UNCODED,
        }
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

static INTERNAL_ERRORS: LazyLock<LogGate<&'static Location<'static>>> = LazyLock::new(LogGate::new);
static IO_ERRORS: LazyLock<LogGate<ErrorKind>> = LazyLock::new(LogGate::new);
static CONFIG_ERRORS: LazyLock<LogGate<Discriminant<crate::ConfigError>>> =
    LazyLock::new(LogGate::new);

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

impl From<crate::ConfigError> for AppErr {
    #[track_caller]
    fn from(value: crate::ConfigError) -> Self {
        // 配置诊断带来源文件路径与键名，只写日志，不进入响应体。
        if let Some(suppressed) = CONFIG_ERRORS.admit(discriminant(&value), Instant::now()) {
            tracing::error!(error = %value, suppressed, "handler configuration error");
        }
        Self::hidden(value.to_string()).with_command_exit(CommandExit::Config)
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
