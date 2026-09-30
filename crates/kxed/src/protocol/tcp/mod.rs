mod codec;
mod runtime;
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
    pub(crate) read: tokio::net::tcp::OwnedReadHalf,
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
                    // 对端 RST 与 FIN 同属对端离开；缓冲区里的残帧仍按不完整帧报错。
                    if self.buffer.is_empty() && peer_departed(error.kind()) {
                        return Ok(None);
                    }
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

fn peer_departed(kind: std::io::ErrorKind) -> bool {
    matches!(
        kind,
        std::io::ErrorKind::ConnectionReset
            | std::io::ErrorKind::ConnectionAborted
            | std::io::ErrorKind::BrokenPipe
    )
}
use crate::{wait_for_watch, AppErr, ConnCtx, Event, Reject, Uid};
use axum::http::StatusCode;
use bytes::{Bytes, BytesMut};
use tokio::io::AsyncReadExt;
use tokio::sync::watch;
