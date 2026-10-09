mod response;
#[cfg(test)]
mod tests;
mod wire;

pub use response::AppErrCode;

use super::log_gate::LogGate;
use super::{CallFailure, FailureClass};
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
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppErr {
    message: String,
    status: StatusCode,
    code: Option<Cow<'static, str>>,
    retry_after_secs: Option<u32>,
    details: Vec<(Cow<'static, str>, String)>,
    fields: Vec<(String, String)>,
    failure: Option<Failure>,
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
            fields: Vec::new(),
            failure: None,
        }
    }

    /// 记下 `failure` 的 `class()` 与 `may_have_executed()`，此后 `CallFailure for AppErr` 用它们而不按状态码推导，跨进程传输时一并保留。
    /// 分类与状态码矛盾时不记录，debug 构建 panic；`failure` 本身没有记录分类（`retry_class` 与 `class` 不同）时也不记录，
    /// 结果仍按状态码判定，`AppErr::internal` 包一层再转换不会从持久重试变成死信。
    #[must_use]
    pub fn with_failure(mut self, failure: &dyn CallFailure) -> Self {
        if failure.retry_class() != failure.class() {
            self.failure = None;
            return self;
        }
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

    /// [`Self::with_failure`] 记下的分类；`AppErr::new` 构造的错误没有记录，`CallFailure::class` 按状态码推导。
    pub fn recorded_class(&self) -> Option<FailureClass> {
        self.failure.map(|failure| failure.class)
    }

    /// 字段级校验错误，JSON 响应体按字段聚合为 `fields: {field: [message, ..]}`；同一字段可多次调用。
    #[must_use]
    pub fn with_field_error(
        mut self,
        field: impl Into<String>,
        message: impl Into<String>,
    ) -> Self {
        self.fields.push((field.into(), message.into()));
        self
    }

    /// 按添加顺序返回 `(field, message)`。
    pub fn field_errors(&self) -> &[(String, String)] {
        &self.fields
    }

    /// 500，响应体固定为 `internal error`；`detail` 只写 `error` 级日志（按调用点限频）。
    /// 要把文案发给客户端时写 `AppErr::new(StatusCode::INTERNAL_SERVER_ERROR, ..)`。
    #[track_caller]
    pub fn internal(detail: impl std::fmt::Display) -> Self {
        let caller = Location::caller();
        if let Some(suppressed) = INTERNAL_ERRORS.admit(caller, Instant::now()) {
            tracing::error!(error = %detail, at = %caller, suppressed, "handler internal error");
        }
        Self::new(StatusCode::INTERNAL_SERVER_ERROR, INTERNAL_MESSAGE)
    }

    /// 请求没有所需身份：401，code `unauthorized`。
    pub fn unauthorized() -> Self {
        Self::new(StatusCode::UNAUTHORIZED, "unauthorized").with_code("unauthorized")
    }

    /// 有身份但缺少角色或权限：403，code `forbidden`。
    pub fn forbidden() -> Self {
        Self::new(StatusCode::FORBIDDEN, "forbidden").with_code("forbidden")
    }

    /// 认证存储故障导致身份缺席，与未登录区分：503，code `authentication_unavailable`。
    pub fn authentication_unavailable() -> Self {
        Self::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "authentication unavailable",
        )
        .with_code("authentication_unavailable")
    }

    /// 取角色与权限的依赖故障：503，code `authorization_unavailable`。
    pub fn authorization_unavailable() -> Self {
        Self::new(StatusCode::SERVICE_UNAVAILABLE, "authorization unavailable")
            .with_code("authorization_unavailable")
    }

    /// 请求没有经过框架 pipeline，拿不到 `RequestContext`：503，code `request_context_unavailable`。
    pub(crate) fn request_context_unavailable() -> Self {
        Self::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "framework request context is unavailable",
        )
        .with_code("request_context_unavailable")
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
}

fn is_code(code: &str) -> bool {
    !code.is_empty()
        && code
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
}

fn is_reserved_key(key: &str) -> bool {
    key == "error" || key == "message" || key == "fields"
}

impl std::fmt::Display for AppErr {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for AppErr {}

/// 没有 `'static` code 的 `AppErr`（未设置，或从 wire 解码）共用的 code。
const UNCODED: &str = "app_error";

/// 经 [`AppErr::with_failure`]（`app_err_of` 等框架转换都经过它）记下的分类优先；没有时按状态码断言：
/// 503 未执行，502/504 结果未知，其余按 `CallRetry` 不重发的 `Settled` 处理；其中的 5xx 在持久重试与
/// `may_have_executed` 上按结果未知处理，因为 500 分不出确定性错误与已提交副作用后的瞬时故障。
impl CallFailure for AppErr {
    fn code(&self) -> &'static str {
        match self.code {
            Some(Cow::Borrowed(code)) => code,
            _ => UNCODED,
        }
    }

    fn class(&self) -> FailureClass {
        if let Some(failure) = self.failure {
            return failure.class;
        }
        match self.status {
            StatusCode::SERVICE_UNAVAILABLE => FailureClass::NotExecuted,
            StatusCode::BAD_GATEWAY | StatusCode::GATEWAY_TIMEOUT => FailureClass::Indeterminate,
            _ => FailureClass::Settled,
        }
    }

    /// 没有记录分类的 5xx 多是 `.map_err(AppErr::internal)?` 传出的瞬时故障，持久重试按 `Indeterminate` 处理。
    fn retry_class(&self) -> FailureClass {
        match self.class() {
            FailureClass::Settled if self.failure.is_none() && self.status.is_server_error() => {
                FailureClass::Indeterminate
            }
            class => class,
        }
    }

    /// 与 [`Self::retry_class`] 同一结论：没有记录分类的 5xx（503 除外）结果未知，按可能已执行处理。
    fn may_have_executed(&self) -> bool {
        self.failure.map_or_else(
            || self.retry_class() == FailureClass::Indeterminate,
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
    fn from(value: std::io::Error) -> Self {
        // io 错误文本可能含路径、地址与 os errno，只写日志，不进入响应体。
        if let Some(suppressed) = IO_ERRORS.admit(value.kind(), Instant::now()) {
            tracing::error!(error = %value, kind = ?value.kind(), suppressed, "handler io error");
        }
        Self::new(StatusCode::INTERNAL_SERVER_ERROR, INTERNAL_MESSAGE)
    }
}

impl From<crate::ConfigError> for AppErr {
    fn from(value: crate::ConfigError) -> Self {
        // 配置诊断带来源文件路径与键名，只写日志，不进入响应体。
        if let Some(suppressed) = CONFIG_ERRORS.admit(discriminant(&value), Instant::now()) {
            tracing::error!(error = %value, suppressed, "handler configuration error");
        }
        Self::new(StatusCode::INTERNAL_SERVER_ERROR, INTERNAL_MESSAGE)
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
        super::app_err_of(&value, permanent)
    }
}
