mod client;
mod codec;
mod procedures;
mod runtime;
mod service;
#[cfg(test)]
mod tests;
mod writer;

pub use client::{
    TcpClient, TcpClientError, TcpClientOptions, TcpClientSession, TcpFrameCorrelator,
    TcpLateResponse, TcpReconnectPolicy, TcpSessionWriter, TcpSubmitOutcome,
};
pub(crate) use runtime::spawn_tcp_accept;
pub use service::TcpService;
pub(crate) use service::{LengthPrefix, TcpDecoder, TcpEncoder, TcpFramer};

pub const MAX_TCP_PAYLOAD: usize = kxed_runtime::fabric::MAX_PAYLOAD;

/// 只在 handler 等待入站数据时计时：只推送、从不调用 `recv` 的 handler 不受约束。
#[derive(Clone, Copy, Debug)]
pub(crate) struct TcpReadTimeouts {
    pub(crate) first_frame: Duration,
    pub(crate) read_idle: Duration,
}

pub struct Tcp {
    pub(crate) read: Box<dyn AsyncRead + Send + Unpin>,
    pub(crate) buffer: BytesMut,
    pub(crate) decoder: Box<dyn TcpDecoder>,
    pub(crate) max_frame_len: usize,
    pub(crate) ctx: ConnCtx,
    pub(crate) shutdown: watch::Receiver<bool>,
    pub(crate) termination: watch::Receiver<bool>,
    pub(crate) timeouts: TcpReadTimeouts,
    pub(crate) first_frame_deadline: Option<Instant>,
    pub(crate) received_any: bool,
    pub(crate) peer: Option<std::net::SocketAddr>,
}

impl Tcp {
    pub(crate) fn new(
        read: Box<dyn AsyncRead + Send + Unpin>,
        decoder: Box<dyn TcpDecoder>,
        max_frame_len: usize,
        ctx: ConnCtx,
        shutdown: watch::Receiver<bool>,
        timeouts: TcpReadTimeouts,
        peer: Option<std::net::SocketAddr>,
    ) -> Self {
        Self {
            read,
            buffer: BytesMut::new(),
            decoder,
            max_frame_len,
            termination: ctx.inner.termination.subscribe(),
            ctx,
            shutdown,
            timeouts,
            first_frame_deadline: None,
            received_any: false,
            peer,
        }
    }

    /// 首帧期限从第一次 `recv` 起算且不随读到的残帧顺延；收到首帧后每次等待读取各计一个空闲期限。
    fn read_deadline(&mut self) -> (Instant, Duration, ReadTimeout) {
        if self.received_any {
            let idle = self.timeouts.read_idle;
            return (Instant::now() + idle, idle, ReadTimeout::ReadIdle);
        }
        let first_frame = self.timeouts.first_frame;
        let deadline = *self
            .first_frame_deadline
            .get_or_insert_with(|| Instant::now() + first_frame);
        (deadline, first_frame, ReadTimeout::FirstFrame)
    }

    pub async fn recv(&mut self) -> std::result::Result<Option<Bytes>, AppErr> {
        if self.ctx.inner.termination.is_requested() {
            tokio::task::yield_now().await;
            return Ok(None);
        }
        loop {
            match self.decoder.decode(&mut self.buffer) {
                Ok(Some(bytes)) if bytes.len() <= MAX_TCP_PAYLOAD => {
                    self.received_any = true;
                    return Ok(Some(bytes));
                }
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
            let (deadline, period, timeout) = self.read_deadline();
            let mut limited = (&mut self.read).take(read_len as u64);
            let read = tokio::select! {
                _ = wait_for_watch(&mut self.termination) => return Ok(None),
                _ = wait_for_watch(&mut self.shutdown) => {
                    self.ctx.inner.terminate();
                    return Ok(None);
                }
                read = kxed_core::read_before_deadline(deadline, period, limited.read_buf(&mut self.buffer)) => read,
            };
            let Some(read) = read else {
                self.ctx.inner.terminate();
                let request_id = self.ctx.request_context().map(RequestContext::request_id);
                record_read_timeout("tcp", timeout, request_id);
                return Ok(None);
            };
            match read {
                Ok(0) => return self.peer_left(),
                Ok(_) => {}
                Err(error) if kxed_core::is_peer_departure(&error) => return self.peer_left(),
                Err(error) => {
                    self.ctx.inner.terminate();
                    return Err(AppErr::from(error));
                }
            }
        }
    }

    /// FIN、RST、探活超时与路由不可达同属对端离开：停在帧边界返回 `None`，缓冲区里的残帧无论哪种离开都按不完整输入拒绝。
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
        super::connection::log_protocol_error("tcp", "codec", "decode", request_id, &error);
        error
    }

    pub fn request_context(&self) -> Option<&RequestContext> {
        self.ctx.request_context()
    }

    pub fn peer_addr(&self) -> Option<std::net::SocketAddr> {
        self.peer
    }

    /// 连接的写入面，可以移出 handler 单独持有，与 `Ws::sink` 同一个合同。
    pub fn sink(&self) -> Arc<dyn ConnectionSink> {
        self.ctx.inner.clone()
    }

    pub fn send<E: Event>(&self, event: E) -> std::result::Result<(), Reject> {
        self.ctx.send(event)
    }

    pub fn send_bytes(&self, bytes: Bytes) -> std::result::Result<(), Reject> {
        self.ctx.send_bytes(bytes)
    }

    pub fn bind(&self, uid: impl Into<Uid>) -> std::result::Result<(), Reject> {
        self.ctx.bind(uid.into())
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

/// 业务 TCP 没有 HTTP 认证层，不带身份；`state`、`config` 等经 `AppCtxAccess` 取所在进程的上下文。
impl AsRef<AppCtx> for Tcp {
    fn as_ref(&self) -> &AppCtx {
        self.ctx.app()
    }
}

use super::read_timeout::{ReadTimeout, record_read_timeout};
use crate::connection::ConnCtx;
use crate::server::wait_for_watch;
use crate::{AppCtx, AppErr};
use bytes::{Bytes, BytesMut};
use kxed_core::http::StatusCode;
use kxed_core::{ConnectionSink, RequestContext};
use kxed_runtime::event::Event;
use kxed_runtime::fabric::{Reject, Uid};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::sync::watch;
use tokio::time::Instant;
