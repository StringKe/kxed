use crate::handler::AppErr;
use crate::transport::ConnectionSink;
use crate::{Identity, Reject, RequestContext, Uid};
use axum::extract::ws::{Message, Utf8Bytes, WebSocket};
use axum::http::StatusCode;
use bytes::Bytes;
use futures_util::stream::SplitStream;
use futures_util::StreamExt;
use std::sync::Arc;
use tokio::sync::watch;

/// WebSocket handler 的读写句柄。读侧持有拆分后的 stream，写侧走 `ConnectionSink`，
/// 因此 kernel 不需要认识 facade 的连接实现。
pub struct Ws {
    stream: SplitStream<WebSocket>,
    sink: Arc<dyn ConnectionSink>,
    shutdown: watch::Receiver<bool>,
}

impl Ws {
    /// host 为每条已升级的连接构造句柄。`shutdown` 变为 true 与其 sender 被丢弃同样视为关停：
    /// `recv` 返回 `None` 并 terminate sink，所以 host 必须在连接存活期间持有 sender。
    pub fn new(
        stream: SplitStream<WebSocket>,
        sink: Arc<dyn ConnectionSink>,
        shutdown: watch::Receiver<bool>,
    ) -> Self {
        Self {
            stream,
            sink,
            shutdown,
        }
    }

    pub fn sink(&self) -> &Arc<dyn ConnectionSink> {
        &self.sink
    }

    pub fn request_context(&self) -> Option<&RequestContext> {
        self.sink.request_context()
    }

    pub fn identity(&self) -> Option<Arc<Identity>> {
        self.sink.identity()
    }

    pub fn identity_for(&self, guard: &str) -> Option<Arc<Identity>> {
        self.sink.identity_for(guard)
    }

    pub fn state<T>(&self) -> Option<Arc<T>>
    where
        T: Send + Sync + 'static,
    {
        self.sink.request_context()?.state::<T>()
    }

    pub async fn recv(&mut self) -> std::result::Result<Option<WsFrame>, AppErr> {
        if self.sink.is_terminated() {
            tokio::task::yield_now().await;
            return Ok(None);
        }
        loop {
            let message = tokio::select! {
                _ = wait_for_watch(&mut self.shutdown) => {
                    self.sink.terminate();
                    return Ok(None);
                }
                message = self.stream.next() => message,
            };
            match message {
                Some(Ok(Message::Text(text))) => return Ok(Some(WsFrame::Text(text))),
                Some(Ok(Message::Binary(bytes))) => return Ok(Some(WsFrame::Binary(bytes))),
                Some(Ok(Message::Close(_))) | None => {
                    self.sink.terminate();
                    return Ok(None);
                }
                Some(Ok(Message::Ping(_))) | Some(Ok(Message::Pong(_))) => continue,
                Some(Err(error)) => {
                    self.sink.terminate();
                    if peer_departed(&error) {
                        return Ok(None);
                    }
                    return Err(AppErr::new(receive_status(&error), error.to_string()));
                }
            }
        }
    }

    pub fn send_bytes(&self, bytes: Bytes) -> std::result::Result<(), Reject> {
        self.sink.send_bytes(bytes)
    }

    pub fn send_text(&self, text: impl Into<Utf8Bytes>) -> std::result::Result<(), Reject> {
        self.sink.send_text(text.into())
    }

    /// 唯一的等待型发送：等待窗口与连接 termination 由 `ConnectionSink` 实现收口。
    pub async fn send_text_wait(
        &self,
        text: impl Into<Utf8Bytes>,
    ) -> std::result::Result<(), Reject> {
        self.sink.send_text_wait(text.into()).await
    }

    pub fn bind(&self, uid: Uid) -> std::result::Result<(), Reject> {
        self.sink.bind(uid)
    }

    pub fn unbind(&self) -> std::result::Result<(), Reject> {
        self.sink.unbind()
    }

    pub fn join(&self, topic: &str) -> std::result::Result<(), Reject> {
        self.sink.join(topic)
    }

    pub fn leave(&self, topic: &str) -> std::result::Result<(), Reject> {
        self.sink.leave(topic)
    }

    pub fn close(&self) -> std::result::Result<(), Reject> {
        self.sink.close()
    }
}

pub enum WsFrame {
    Text(Utf8Bytes),
    Binary(Bytes),
}

impl WsFrame {
    pub fn json<T: serde::de::DeserializeOwned>(&self) -> std::result::Result<T, AppErr> {
        match self {
            Self::Text(text) => serde_json::from_str(text.as_str()),
            Self::Binary(bytes) => serde_json::from_slice(bytes),
        }
        .map_err(|error| AppErr::new(StatusCode::BAD_REQUEST, error.to_string()))
    }
}

/// 客户端进程被杀或网络中断时不会发 close 帧，这与正常关闭同属对端离开，不是 handler 错误。
fn peer_departed(error: &axum::Error) -> bool {
    use tungstenite::error::ProtocolError;
    use tungstenite::Error;
    match std::error::Error::source(error).and_then(|source| source.downcast_ref::<Error>()) {
        Some(Error::ConnectionClosed | Error::AlreadyClosed) => true,
        Some(Error::Protocol(ProtocolError::ResetWithoutClosingHandshake)) => true,
        Some(Error::Io(error)) => matches!(
            error.kind(),
            std::io::ErrorKind::ConnectionReset
                | std::io::ErrorKind::ConnectionAborted
                | std::io::ErrorKind::BrokenPipe
                | std::io::ErrorKind::UnexpectedEof
        ),
        _ => false,
    }
}

/// 超限、协议违规与非法 UTF-8 是对端的错误，与 HTTP 的 4xx 同类；只有本端 I/O 故障才是 500。
fn receive_status(error: &axum::Error) -> StatusCode {
    use tungstenite::Error;
    match std::error::Error::source(error).and_then(|source| source.downcast_ref::<Error>()) {
        Some(Error::Capacity(_) | Error::Protocol(_) | Error::Utf8(_) | Error::AttackAttempt) => {
            StatusCode::BAD_REQUEST
        }
        _ => StatusCode::INTERNAL_SERVER_ERROR,
    }
}

/// `wait_for` 先检查当前值，select 之前已经发出的关停不会被错过；返回的 Ref 持有读锁，立即丢弃。
async fn wait_for_watch(shutdown: &mut watch::Receiver<bool>) {
    let _ = shutdown.wait_for(|stopped| *stopped).await;
}
