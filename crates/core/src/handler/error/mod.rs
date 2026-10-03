mod response;
#[cfg(test)]
mod tests;
mod wire;

pub use response::AppErrCode;

use super::log_gate::LogGate;
use crate::Reject;
use axum::http::StatusCode;
use std::borrow::Cow;
use std::io::ErrorKind;
use std::mem::{discriminant, Discriminant};
use std::sync::LazyLock;
use std::time::{Duration, Instant};

/// HTTP/application error。Fabric overload 会映射为 HTTP 503，不会在应用代码中混合
/// 这两个错误域。带 code 或 detail 时响应体是 JSON，否则是纯文本 message。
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
#[derive(Debug, Clone)]
pub struct AppErr {
    message: String,
    status: StatusCode,
    code: Option<Cow<'static, str>>,
    retry_after_secs: Option<u32>,
    details: Vec<(Cow<'static, str>, String)>,
}

impl AppErr {
    pub fn new(status: StatusCode, message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            status,
            code: None,
            retry_after_secs: None,
            details: Vec::new(),
        }
    }

    pub fn message(message: impl Into<String>) -> Self {
        Self::new(StatusCode::INTERNAL_SERVER_ERROR, message)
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
    key == "error" || key == "message"
}

impl std::fmt::Display for AppErr {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for AppErr {}

impl From<String> for AppErr {
    fn from(value: String) -> Self {
        Self::message(value)
    }
}

impl From<&str> for AppErr {
    fn from(value: &str) -> Self {
        Self::message(value)
    }
}

static IO_ERRORS: LazyLock<LogGate<ErrorKind>> = LazyLock::new(LogGate::new);
static CONFIG_ERRORS: LazyLock<LogGate<Discriminant<crate::ConfigError>>> =
    LazyLock::new(LogGate::new);

impl From<std::io::Error> for AppErr {
    fn from(value: std::io::Error) -> Self {
        // io 错误文本可能含路径、地址与 os errno，只写日志，不进入响应体。
        if let Some(suppressed) = IO_ERRORS.admit(value.kind(), Instant::now()) {
            tracing::error!(error = %value, kind = ?value.kind(), suppressed, "handler io error");
        }
        Self::message("internal error")
    }
}

impl From<crate::ConfigError> for AppErr {
    fn from(value: crate::ConfigError) -> Self {
        // 配置诊断带来源文件路径与键名，只写日志，不进入响应体。
        if let Some(suppressed) = CONFIG_ERRORS.admit(discriminant(&value), Instant::now()) {
            tracing::error!(error = %value, suppressed, "handler configuration error");
        }
        Self::message("internal error")
    }
}

impl From<Reject> for AppErr {
    fn from(value: Reject) -> Self {
        let status = match value {
            Reject::Busy | Reject::Closed | Reject::PeerDead => StatusCode::SERVICE_UNAVAILABLE,
            Reject::NoRoute => StatusCode::NOT_FOUND,
            Reject::TooLarge => StatusCode::PAYLOAD_TOO_LARGE,
            Reject::Encode => StatusCode::INTERNAL_SERVER_ERROR,
        };
        Self::new(status, value.to_string()).with_code(value.code())
    }
}
