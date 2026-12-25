//! 无第三方 WebSocket 协议栈依赖的核心类型：`Utf8Bytes`、`WsMessage`、`WsError`、`WebSocket`、`WsUpgrade`。

mod sha1;
#[cfg(test)]
mod tests;
mod upgrade;

pub use sha1::derive_ws_accept_key;
pub use upgrade::{
    WsUpgrade, WsUpgradeConfig, WsUpgradeDriver, WsUpgradeSpawner, is_websocket_upgrade,
};

use bytes::Bytes;
use futures_util::{Sink, SinkExt, Stream, StreamExt};
use http::StatusCode;
use std::fmt;
use std::hash::{Hash, Hasher};
use std::ops::Deref;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};

#[derive(Clone)]
enum Utf8Inner {
    Static(&'static str),
    Shared(Arc<str>),
}

struct ArcStrBytes(Arc<str>);

impl AsRef<[u8]> for ArcStrBytes {
    fn as_ref(&self) -> &[u8] {
        self.0.as_bytes()
    }
}

/// 已校验 UTF-8 有效性的只读字节串，用于 WebSocket 文本帧；构造时校验一次，取值零开销。
#[derive(Clone)]
pub struct Utf8Bytes(Utf8Inner);

impl Default for Utf8Bytes {
    fn default() -> Self {
        Self(Utf8Inner::Static(""))
    }
}

impl PartialEq for Utf8Bytes {
    fn eq(&self, other: &Self) -> bool {
        self.as_str() == other.as_str()
    }
}

impl Eq for Utf8Bytes {}

impl Hash for Utf8Bytes {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.as_str().hash(state);
    }
}

impl Utf8Bytes {
    pub fn from_static(text: &'static str) -> Self {
        Self(Utf8Inner::Static(text))
    }

    pub fn as_str(&self) -> &str {
        match &self.0 {
            Utf8Inner::Static(s) => s,
            Utf8Inner::Shared(s) => s.as_ref(),
        }
    }

    pub fn as_bytes(&self) -> &[u8] {
        self.as_str().as_bytes()
    }

    pub fn into_bytes(self) -> Bytes {
        match self.0 {
            Utf8Inner::Static(s) => Bytes::from_static(s.as_bytes()),
            Utf8Inner::Shared(s) => Bytes::from_owner(ArcStrBytes(s)),
        }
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
        Self(Utf8Inner::Shared(Arc::from(text)))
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
        let text = std::str::from_utf8(&bytes)?;
        Ok(Self(Utf8Inner::Shared(Arc::from(text))))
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

/// 传给 [`WebSocket`] 的类型擦除消息发送端。
pub type WsSink = Pin<Box<dyn Sink<WsMessage, Error = WsError> + Send>>;
/// 传给 [`WebSocket`] 的类型擦除消息接收端。
pub type WsStream = Pin<Box<dyn Stream<Item = Result<WsMessage, WsError>> + Send>>;

/// 已完成 RFC 6455 握手的双向 WebSocket 连接，由 [`WsUpgrade::on_upgrade`] 交给业务回调。
pub struct WebSocket {
    sink: WsSink,
    stream: WsStream,
    protocol: Option<String>,
}

impl fmt::Debug for WebSocket {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WebSocket")
            .field("protocol", &self.protocol)
            .finish_non_exhaustive()
    }
}

impl WebSocket {
    pub fn new(sink: WsSink, stream: WsStream, protocol: Option<String>) -> Self {
        Self {
            sink,
            stream,
            protocol,
        }
    }

    pub fn protocol(&self) -> Option<&str> {
        self.protocol.as_deref()
    }

    pub async fn send(&mut self, msg: WsMessage) -> Result<(), WsError> {
        self.sink.send(msg).await
    }

    pub async fn recv(&mut self) -> Option<Result<WsMessage, WsError>> {
        self.stream.next().await
    }

    pub async fn close(mut self) -> Result<(), WsError> {
        self.sink.close().await
    }

    pub fn split(self) -> (WsSink, WsStream) {
        (self.sink, self.stream)
    }
}

impl Stream for WebSocket {
    type Item = Result<WsMessage, WsError>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        self.stream.as_mut().poll_next(cx)
    }
}

impl Sink<WsMessage> for WebSocket {
    type Error = WsError;

    fn poll_ready(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        self.sink.as_mut().poll_ready(cx)
    }

    fn start_send(mut self: Pin<&mut Self>, item: WsMessage) -> Result<(), Self::Error> {
        self.sink.as_mut().start_send(item)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        self.sink.as_mut().poll_flush(cx)
    }

    fn poll_close(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        self.sink.as_mut().poll_close(cx)
    }
}
