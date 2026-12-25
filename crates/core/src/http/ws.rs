//! 无第三方 WebSocket 协议栈依赖的核心类型：`Utf8Bytes`、`WsMessage`、`WsError`、`WsUpgrade`。

use super::body::{Body, Response};
use super::extract::FromRequestParts;
use crate::handler::AppErr;
use base64::Engine;
use bytes::Bytes;
use http::header::{
    CONNECTION, HeaderName, HeaderValue, SEC_WEBSOCKET_ACCEPT, SEC_WEBSOCKET_KEY,
    SEC_WEBSOCKET_PROTOCOL, SEC_WEBSOCKET_VERSION, UPGRADE,
};
use http::request::Parts;
use http::{HeaderMap, Method, StatusCode};
use std::fmt;
use std::ops::Deref;

/// 已校验 UTF-8 有效性的只读字节串，用于 WebSocket 文本帧。
#[derive(Clone, Default, PartialEq, Eq, Hash)]
pub struct Utf8Bytes(Bytes);

impl Utf8Bytes {
    pub fn from_static(text: &'static str) -> Self {
        Self(Bytes::from_static(text.as_bytes()))
    }

    pub fn as_str(&self) -> &str {
        std::str::from_utf8(&self.0).unwrap_or_default()
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }

    pub fn into_bytes(self) -> Bytes {
        self.0
    }
}

impl Deref for Utf8Bytes {
    type Target = str;

    fn deref(&self) -> &Self::Target {
        self.as_str()
    }
}

impl fmt::Debug for Utf8Bytes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(self.as_str(), f)
    }
}

impl fmt::Display for Utf8Bytes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self.as_str(), f)
    }
}

impl From<String> for Utf8Bytes {
    fn from(text: String) -> Self {
        Self(Bytes::from(text))
    }
}

impl From<&'static str> for Utf8Bytes {
    fn from(text: &'static str) -> Self {
        Self::from_static(text)
    }
}

impl TryFrom<Bytes> for Utf8Bytes {
    type Error = std::str::Utf8Error;

    fn try_from(bytes: Bytes) -> Result<Self, Self::Error> {
        let _ = std::str::from_utf8(&bytes)?;
        Ok(Self(bytes))
    }
}

impl TryFrom<Vec<u8>> for Utf8Bytes {
    type Error = std::string::FromUtf8Error;

    fn try_from(bytes: Vec<u8>) -> Result<Self, Self::Error> {
        String::from_utf8(bytes).map(Self::from)
    }
}

/// WebSocket 关闭帧载荷。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CloseFrame {
    pub code: u16,
    pub reason: Utf8Bytes,
}

/// 统一 WebSocket 消息枚举（与底层传输实现解耦）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WsMessage {
    Text(Utf8Bytes),
    Binary(Bytes),
    Ping(Bytes),
    Pong(Bytes),
    Close(Option<CloseFrame>),
}

/// 统一 WebSocket 错误类型。
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum WsError {
    #[error("websocket connection closed")]
    Closed,
    #[error("websocket connection reset without closing handshake")]
    ResetWithoutClosingHandshake,
    #[error("websocket message or frame exceeded capacity: {0}")]
    Capacity(String),
    #[error("websocket protocol error: {0}")]
    Protocol(String),
    #[error("websocket invalid UTF-8: {0}")]
    Utf8(String),
    #[error("websocket I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("{0}")]
    Other(String),
}

impl WsError {
    /// 对端正常关闭、未握手 RST 或对端网络离开均视为对端离去，而非服务端错误。
    pub fn is_peer_departure(&self) -> bool {
        match self {
            Self::Closed | Self::ResetWithoutClosingHandshake => true,
            Self::Io(err) => crate::transport::is_peer_departure(err),
            _ => false,
        }
    }

    pub fn is_message_too_big(&self) -> bool {
        matches!(self, Self::Capacity(_))
    }

    pub fn status_code(&self) -> StatusCode {
        match self {
            Self::Capacity(_) | Self::Protocol(_) | Self::Utf8(_) => StatusCode::BAD_REQUEST,
            _ => StatusCode::INTERNAL_SERVER_ERROR,
        }
    }
}

/// RFC 6455 WebSocket 握手请求提取器（纯协议校验，实际连接升级由 `kxed` 协议层驱动）。
#[derive(Clone, Debug)]
pub struct WsUpgrade {
    sec_websocket_key: String,
    requested_protocols: Vec<String>,
    selected_protocol: Option<String>,
    max_message_size: usize,
    max_frame_size: usize,
}

impl WsUpgrade {
    pub const DEFAULT_MAX_PAYLOAD: usize = 64 * 1024;

    pub fn sec_websocket_key(&self) -> &str {
        &self.sec_websocket_key
    }

    pub fn requested_protocols(&self) -> &[String] {
        &self.requested_protocols
    }

    pub fn selected_protocol(&self) -> Option<&str> {
        self.selected_protocol.as_deref()
    }

    pub fn max_message_size(&self) -> usize {
        self.max_message_size
    }

    pub fn max_frame_size(&self) -> usize {
        self.max_frame_size
    }

    /// 按服务端偏好挑选第一个匹配的客户端子协议（不回显 `bearer.*`）。
    pub fn protocols<'a>(mut self, supported: impl IntoIterator<Item = &'a str>) -> Self {
        let supported: Vec<&str> = supported.into_iter().collect();
        self.selected_protocol = self
            .requested_protocols
            .iter()
            .find(|req| !req.starts_with("bearer.") && supported.contains(&req.as_str()))
            .cloned();
        self
    }

    pub fn with_max_message_size(mut self, max: usize) -> Self {
        self.max_message_size = max;
        self
    }

    pub fn with_max_frame_size(mut self, max: usize) -> Self {
        self.max_frame_size = max;
        self
    }

    /// 生成 RFC 6455 `101 Switching Protocols` 握手响应（带 `Sec-WebSocket-Accept`）。
    pub fn accept_response(&self, accept_key: &str) -> Response {
        let mut res = Response::new(Body::empty());
        *res.status_mut() = StatusCode::SWITCHING_PROTOCOLS;
        let headers = res.headers_mut();
        headers.insert(UPGRADE, HeaderValue::from_static("websocket"));
        headers.insert(CONNECTION, HeaderValue::from_static("Upgrade"));
        if let Ok(val) = HeaderValue::from_str(accept_key) {
            headers.insert(SEC_WEBSOCKET_ACCEPT, val);
        }
        if let Some(proto) = &self.selected_protocol
            && let Ok(val) = HeaderValue::from_str(proto)
        {
            headers.insert(SEC_WEBSOCKET_PROTOCOL, val);
        }
        res
    }
}

/// 检查请求头是否构成 WebSocket 升级意图（多值/逗号分隔 token 解析）。
pub fn is_websocket_upgrade(headers: &HeaderMap) -> bool {
    header_has_token(headers, &UPGRADE, "websocket")
        && header_has_token(headers, &CONNECTION, "upgrade")
}

fn header_has_token(headers: &HeaderMap, name: &HeaderName, target: &str) -> bool {
    headers
        .get_all(name)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(','))
        .any(|token| token.trim().eq_ignore_ascii_case(target))
}

fn single_header<'a>(headers: &'a HeaderMap, name: &HeaderName) -> Result<&'a str, AppErr> {
    let mut values = headers.get_all(name).iter();
    let Some(first) = values.next() else {
        return Err(
            AppErr::new(StatusCode::BAD_REQUEST, format!("missing `{name}` header"))
                .with_code("invalid_websocket_upgrade"),
        );
    };
    if values.next().is_some() {
        return Err(AppErr::new(
            StatusCode::BAD_REQUEST,
            format!("duplicate `{name}` header"),
        )
        .with_code("invalid_websocket_upgrade"));
    }
    first.to_str().map(str::trim).map_err(|_| {
        AppErr::new(StatusCode::BAD_REQUEST, format!("invalid `{name}` header"))
            .with_code("invalid_websocket_upgrade")
    })
}

impl<S: Send + Sync> FromRequestParts<S> for WsUpgrade {
    type Rejection = AppErr;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        if parts.method != Method::GET {
            return Err(AppErr::new(
                StatusCode::METHOD_NOT_ALLOWED,
                "WebSocket upgrade requires GET",
            )
            .with_code("invalid_websocket_upgrade"));
        }
        if !is_websocket_upgrade(&parts.headers) {
            return Err(AppErr::new(
                StatusCode::UPGRADE_REQUIRED,
                "missing WebSocket upgrade headers",
            )
            .with_code("invalid_websocket_upgrade"));
        }
        let version = single_header(&parts.headers, &SEC_WEBSOCKET_VERSION)?;
        if version != "13" {
            return Err(
                AppErr::new(StatusCode::BAD_REQUEST, "unsupported Sec-WebSocket-Version")
                    .with_code("invalid_websocket_upgrade"),
            );
        }
        let key = single_header(&parts.headers, &SEC_WEBSOCKET_KEY)?;
        let decoded = base64::engine::general_purpose::STANDARD
            .decode(key)
            .map_err(|_| {
                AppErr::new(StatusCode::BAD_REQUEST, "invalid Sec-WebSocket-Key")
                    .with_code("invalid_websocket_upgrade")
            })?;
        if decoded.len() != 16 {
            return Err(AppErr::new(
                StatusCode::BAD_REQUEST,
                "Sec-WebSocket-Key must decode to 16 bytes",
            )
            .with_code("invalid_websocket_upgrade"));
        }
        let requested_protocols = parts
            .headers
            .get_all(SEC_WEBSOCKET_PROTOCOL)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .flat_map(|v| v.split(','))
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
            .collect();
        Ok(Self {
            sec_websocket_key: key.to_owned(),
            requested_protocols,
            selected_protocol: None,
            max_message_size: Self::DEFAULT_MAX_PAYLOAD,
            max_frame_size: Self::DEFAULT_MAX_PAYLOAD,
        })
    }
}
