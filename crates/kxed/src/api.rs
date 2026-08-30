/// framework 层供 `main` 使用的 Result。
/// 此类型有意不进入 `prelude`，以保留普通的 `Result<T, E>` 签名。
pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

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

impl From<std::io::Error> for AppErr {
    fn from(value: std::io::Error) -> Self {
        Self::message(value.to_string())
    }
}

impl From<Reject> for AppErr {
    fn from(value: Reject) -> Self {
        let status = match value {
            Reject::Busy | Reject::Closed | Reject::PeerDead => StatusCode::SERVICE_UNAVAILABLE,
            Reject::NoRoute => StatusCode::NOT_FOUND,
            Reject::TooLarge => StatusCode::PAYLOAD_TOO_LARGE,
        };
        Self::new(status, format!("{value:?}"))
    }
}

#[derive(Clone)]
pub struct JobCtx {
    runtime: Weak<Runtime>,
}

impl JobCtx {
    pub fn current() -> Self {
        Self {
            runtime: active_runtime_weak(),
        }
    }

    pub fn push<E: Event>(&self, uid: Uid, event: E) -> std::result::Result<(), Reject> {
        let runtime = self.runtime.upgrade().ok_or(Reject::Closed)?;
        push_with_runtime(&runtime, &uid, &event)
    }

    pub fn broadcast<E: Event>(&self, topic: &str, event: E) -> std::result::Result<(), Reject> {
        let runtime = self.runtime.upgrade().ok_or(Reject::Closed)?;
        broadcast_with_runtime(&runtime, topic, &event)
    }
}

use crate::{
    active_runtime_weak, broadcast_with_runtime, push_with_runtime, Event, Reject, Runtime, Uid,
};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use std::sync::Weak;
