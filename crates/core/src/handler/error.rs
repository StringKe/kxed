use super::log_gate::LogGate;
use crate::Reject;
use axum::http::header::RETRY_AFTER;
use axum::http::{HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use std::io::ErrorKind;
use std::mem::{discriminant, Discriminant};
use std::sync::LazyLock;
use std::time::Instant;

/// HTTP/application error。Fabric overload 会映射为 HTTP 503，不会在应用代码中混合
/// 这两个错误域。
#[derive(Debug, Clone)]
pub struct AppErr {
    message: String,
    status: StatusCode,
}

impl AppErr {
    pub fn new(status: StatusCode, message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            status,
        }
    }

    pub fn message(message: impl Into<String>) -> Self {
        Self::new(StatusCode::INTERNAL_SERVER_ERROR, message)
    }

    pub fn status(&self) -> StatusCode {
        self.status
    }
}

impl std::fmt::Display for AppErr {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for AppErr {}

impl serde::Serialize for AppErr {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        serde::Serialize::serialize(&(self.status.as_u16(), &self.message), serializer)
    }
}

impl<'de> serde::Deserialize<'de> for AppErr {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let (status, message) = <(u16, String) as serde::Deserialize>::deserialize(deserializer)?;
        let status = StatusCode::from_u16(status).map_err(serde::de::Error::custom)?;
        Ok(Self { message, status })
    }
}

impl IntoResponse for AppErr {
    fn into_response(self) -> Response {
        if self.status == StatusCode::SERVICE_UNAVAILABLE {
            // 过载与关闭中的 503 是暂时状态，给客户端一个最小退避，避免立即重试放大过载。
            return (
                self.status,
                [(RETRY_AFTER, HeaderValue::from_static("1"))],
                self.message,
            )
                .into_response();
        }
        (self.status, self.message).into_response()
    }
}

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
        Self::new(status, format!("{value:?}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn service_unavailable_responses_carry_retry_after() {
        for reject in [Reject::Busy, Reject::Closed, Reject::PeerDead] {
            let response = AppErr::from(reject).into_response();
            assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
            assert_eq!(response.headers().get(RETRY_AFTER).unwrap(), "1");
        }
        let response = AppErr::from(Reject::NoRoute).into_response();
        assert!(response.headers().get(RETRY_AFTER).is_none());
    }

    /// 日志限频不改变响应：同一类错误连续发生时每次都是不带原文的 500。
    #[test]
    fn rate_limited_io_and_config_errors_still_answer_internal_error() {
        for _ in 0..3 {
            let io = AppErr::from(std::io::Error::new(ErrorKind::StorageFull, "/data/x"));
            assert_eq!(io.status(), StatusCode::INTERNAL_SERVER_ERROR);
            assert_eq!(io.to_string(), "internal error");
            let config = AppErr::from(crate::ConfigError::Unavailable);
            assert_eq!(config.status(), StatusCode::INTERNAL_SERVER_ERROR);
            assert_eq!(config.to_string(), "internal error");
        }
    }
}
