mod codec;
mod runtime;
#[cfg(test)]
mod tests;
mod writer;

pub(crate) use runtime::spawn_tcp_accept;

pub const MAX_TCP_PAYLOAD: usize = kxed_fabric::MAX_PAYLOAD;

/// 业务 TCP 连接使用的 streaming codec，所有连接共享一个实例。
/// 解码状态属于连接：`decoder` 在每条连接建立时调用一次。
/// `encode` 追加一个 frame，解码后的 payload 仍限制为 64KiB。
pub trait TcpFramer: Send + Sync + 'static {
    fn max_frame_len(&self) -> usize;

    fn decoder(&self) -> Box<dyn TcpDecoder>;

    fn encode(&self, payload: &[u8], destination: &mut BytesMut)
        -> std::result::Result<(), AppErr>;
}

/// 单条连接的解码器。`decode` 每次最多消耗一个 frame；`Ok(None)` 表示需要更多 bytes，
/// 此后 `source` 只在尾部追加，解码器可记住已扫描的前缀，不必每次从头重扫。
pub trait TcpDecoder: Send + 'static {
    fn decode(&mut self, source: &mut BytesMut) -> std::result::Result<Option<Bytes>, AppErr>;
}

/// 默认的 `u32le payload_length | payload` 业务 TCP framing。
#[derive(Clone, Copy, Debug, Default)]
pub struct LengthPrefixTcpFramer;

impl TcpDecoder for LengthPrefixTcpFramer {
    fn decode(&mut self, source: &mut BytesMut) -> std::result::Result<Option<Bytes>, AppErr> {
        codec::decode_frame(source)
            .map_err(|error| AppErr::new(StatusCode::BAD_REQUEST, error.to_string()))
    }
}

impl TcpFramer for LengthPrefixTcpFramer {
    fn max_frame_len(&self) -> usize {
        MAX_TCP_PAYLOAD + 4
    }

    fn decoder(&self) -> Box<dyn TcpDecoder> {
        Box::new(*self)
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
    pub(crate) read: Box<dyn AsyncRead + Send + Unpin>,
    pub(crate) buffer: BytesMut,
    pub(crate) decoder: Box<dyn TcpDecoder>,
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
            match self.decoder.decode(&mut self.buffer) {
                Ok(Some(bytes)) if bytes.len() <= MAX_TCP_PAYLOAD => return Ok(Some(bytes)),
                Ok(Some(_)) => {
                    return Err(self.reject_input(AppErr::new(
                        StatusCode::BAD_REQUEST,
                        "TCP frame payload exceeds 64KiB",
                    )));
                }
                Ok(None) => {}
                Err(error) => return Err(self.reject_input(error)),
            }

            let max_frame_len = self.max_frame_len;
            if self.buffer.len() >= max_frame_len {
                return Err(self.reject_input(AppErr::new(
                    StatusCode::BAD_REQUEST,
                    format!("TCP frame exceeds configured wire limit of {max_frame_len} bytes"),
                )));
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
            match read {
                Ok(0) => return self.peer_left(),
                Ok(_) => {}
                Err(error) if peer_departed(error.kind()) => return self.peer_left(),
                Err(error) => {
                    self.ctx.inner.terminate();
                    return Err(AppErr::message(error.to_string()));
                }
            }
        }
    }

    /// FIN、RST、探活超时与路由不可达同属对端离开：停在帧边界返回 `None`，
    /// 缓冲区里的残帧无论哪种离开都按不完整输入拒绝。
    fn peer_left(&self) -> std::result::Result<Option<Bytes>, AppErr> {
        if self.buffer.is_empty() {
            self.ctx.inner.terminate();
            return Ok(None);
        }
        Err(self.reject_input(AppErr::new(
            StatusCode::BAD_REQUEST,
            "TCP connection ended with an incomplete frame",
        )))
    }

    /// 超限、解码失败与残帧都在返回 `Err` 前终止连接，并按状态码分级记录，业务是否传出错误都留痕。
    fn reject_input(&self, error: AppErr) -> AppErr {
        self.ctx.inner.terminate();
        let request_id = self
            .ctx
            .request_context()
            .map(|request| request.request_id());
        super::connection::log_protocol_error("tcp", "framer", "decode", request_id, &error);
        error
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

/// keepalive 或 `TCP_USER_TIMEOUT` 断开静默消失的客户端时读到 `TimedOut`，路由失效时读到不可达，
/// 与 RST 一样只说明对端已不在，不是本端故障。
fn peer_departed(kind: std::io::ErrorKind) -> bool {
    use std::io::ErrorKind;
    matches!(
        kind,
        ErrorKind::ConnectionReset
            | ErrorKind::ConnectionAborted
            | ErrorKind::BrokenPipe
            | ErrorKind::UnexpectedEof
            | ErrorKind::NotConnected
            | ErrorKind::TimedOut
            | ErrorKind::HostUnreachable
            | ErrorKind::NetworkUnreachable
            | ErrorKind::NetworkDown
    )
}

use crate::{wait_for_watch, AppErr, ConnCtx, Event, Reject, Uid};
use axum::http::StatusCode;
use bytes::{Bytes, BytesMut};
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::sync::watch;
