mod codec;
mod runtime;

pub(crate) use runtime::spawn_tcp_accept;

pub const MAX_TCP_PAYLOAD: usize = kxed_fabric::MAX_PAYLOAD;

/// 业务 TCP 连接使用的 streaming codec。
/// `decode` 每次最多消耗一个 frame；`Ok(None)` 表示需要更多 bytes，且受 `max_frame_len` 限制。
/// `encode` 追加一个 frame，解码后的 payload 仍限制为 64KiB。
pub trait TcpFramer: Send + Sync + 'static {
    fn max_frame_len(&self) -> usize;

    fn decode(&self, source: &mut BytesMut) -> std::result::Result<Option<Bytes>, AppErr>;

    fn encode(&self, payload: &[u8], destination: &mut BytesMut)
        -> std::result::Result<(), AppErr>;
}

/// 默认的 `u32le payload_length | payload` 业务 TCP framing。
#[derive(Clone, Copy, Debug, Default)]
pub struct LengthPrefixTcpFramer;

impl TcpFramer for LengthPrefixTcpFramer {
    fn max_frame_len(&self) -> usize {
        MAX_TCP_PAYLOAD + 4
    }

    fn decode(&self, source: &mut BytesMut) -> std::result::Result<Option<Bytes>, AppErr> {
        codec::decode_frame(source)
            .map_err(|error| AppErr::new(StatusCode::BAD_REQUEST, error.to_string()))
    }

    fn encode(
        &self,
        payload: &[u8],
        destination: &mut BytesMut,
    ) -> std::result::Result<(), AppErr> {
        codec::encode_frame(payload, destination)
            .map_err(|error| AppErr::new(StatusCode::BAD_REQUEST, error.to_string()))
    }
}

pub struct Tcp {
    pub(crate) read: tokio::net::tcp::OwnedReadHalf,
    pub(crate) buffer: BytesMut,
    pub(crate) framer: Arc<dyn TcpFramer>,
    pub(crate) max_frame_len: usize,
    pub(crate) ctx: ConnCtx,
    pub(crate) shutdown: watch::Receiver<bool>,
}

impl Tcp {
    pub async fn recv(&mut self) -> std::result::Result<Option<Bytes>, AppErr> {
        if self.ctx.inner.termination.is_requested() {
            tokio::task::yield_now().await;
            return Ok(None);
        }
        loop {
            match self.framer.decode(&mut self.buffer) {
                Ok(Some(bytes)) if bytes.len() <= MAX_TCP_PAYLOAD => return Ok(Some(bytes)),
                Ok(Some(_)) => {
                    self.ctx.inner.terminate();
                    return Err(AppErr::new(
                        StatusCode::BAD_REQUEST,
                        "TCP frame payload exceeds 64KiB",
                    ));
                }
                Ok(None) => {}
                Err(error) => {
                    self.ctx.inner.terminate();
                    tracing::error!(
                        category = "app_error",
                        status = error.status().as_u16(),
                        handler = "framer",
                        protocol = "tcp",
                        lifecycle = "decode",
                        "protocol framer failed"
                    );
                    return Err(error);
                }
            }

            let max_frame_len = self.max_frame_len;
            if self.buffer.len() >= max_frame_len {
                self.ctx.inner.terminate();
                return Err(AppErr::new(
                    StatusCode::BAD_REQUEST,
                    format!("TCP frame exceeds configured wire limit of {max_frame_len} bytes"),
                ));
            }

            let read_len = 8192.min(max_frame_len - self.buffer.len());
            self.buffer.reserve(read_len);
            let mut limited = (&mut self.read).take(read_len as u64);
            let read = tokio::select! {
                _ = wait_for_watch(&mut self.shutdown) => {
                    self.ctx.inner.terminate();
                    return Ok(None);
                }
                read = limited.read_buf(&mut self.buffer) => read,
            };
            let read = match read {
                Ok(read) => read,
                Err(error) => {
                    self.ctx.inner.terminate();
                    return Err(AppErr::message(error.to_string()));
                }
            };
            if read == 0 {
                self.ctx.inner.terminate();
                return if self.buffer.is_empty() {
                    Ok(None)
                } else {
                    Err(AppErr::new(
                        StatusCode::BAD_REQUEST,
                        "TCP connection ended with an incomplete frame",
                    ))
                };
            }
        }
    }

    pub fn send<E: Event>(&self, event: E) -> std::result::Result<(), Reject> {
        self.ctx.send(event)
    }

    pub fn send_bytes(&self, bytes: Bytes) -> std::result::Result<(), Reject> {
        self.ctx.send_bytes(bytes)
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
use crate::{wait_for_watch, AppErr, ConnCtx, Event, Reject, Uid};
use axum::http::StatusCode;
use bytes::{Bytes, BytesMut};
use std::sync::Arc;
use tokio::io::AsyncReadExt;
use tokio::sync::watch;
