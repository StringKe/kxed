use crate::{wait_for_watch, AppErr, ConnCtx, Event, Reject, Uid};
use axum::extract::ws::{Message, Utf8Bytes, WebSocket};
use axum::http::StatusCode;
use bytes::Bytes;
use futures_util::StreamExt;
use tokio::sync::watch;

pub struct Ws {
    pub(crate) stream: futures_util::stream::SplitStream<WebSocket>,
    pub(crate) ctx: ConnCtx,
    pub(crate) shutdown: watch::Receiver<bool>,
}

impl Ws {
    pub async fn recv(&mut self) -> std::result::Result<Option<WsFrame>, AppErr> {
        if self.ctx.inner.termination.is_requested() {
            tokio::task::yield_now().await;
            return Ok(None);
        }
        loop {
            let message = tokio::select! {
                _ = wait_for_watch(&mut self.shutdown) => {
                    self.ctx.inner.terminate();
                    return Ok(None);
                }
                message = self.stream.next() => message,
            };
            match message {
                Some(Ok(Message::Text(text))) => return Ok(Some(WsFrame::Text(text))),
                Some(Ok(Message::Binary(bytes))) => return Ok(Some(WsFrame::Binary(bytes))),
                Some(Ok(Message::Close(_))) | None => {
                    self.ctx.inner.terminate();
                    return Ok(None);
                }
                Some(Ok(Message::Ping(_))) | Some(Ok(Message::Pong(_))) => continue,
                Some(Err(error)) => {
                    self.ctx.inner.terminate();
                    return Err(AppErr::message(error.to_string()));
                }
            }
        }
    }

    pub fn send<E: Event>(&self, event: E) -> std::result::Result<(), Reject> {
        self.ctx.send(event)
    }

    pub fn send_bytes(&self, bytes: Bytes) -> std::result::Result<(), Reject> {
        self.ctx.send_bytes(bytes)
    }

    pub fn send_text(&self, text: impl Into<String>) -> std::result::Result<(), Reject> {
        self.ctx.send_text(text)
    }

    /// 唯一的等待型发送：等待最多 1 秒，超时返回 `Busy`，连接 terminate 时立即返回 `Closed`。
    pub async fn send_text_wait(&self, text: impl Into<String>) -> std::result::Result<(), Reject> {
        self.ctx.inner.send_text_wait(text.into()).await
    }

    pub fn bind(&self, uid: Uid) -> std::result::Result<(), Reject> {
        self.ctx.bind(uid)
    }

    pub fn unbind(&self) -> std::result::Result<(), Reject> {
        self.ctx.unbind()
    }

    pub fn join(&self, topic: &str) -> std::result::Result<(), Reject> {
        self.ctx.join(topic)
    }

    pub fn leave(&self, topic: &str) -> std::result::Result<(), Reject> {
        self.ctx.leave(topic)
    }

    pub fn close(&self) -> std::result::Result<(), Reject> {
        self.ctx.close()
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
