//! hyper 在请求体未读完就结束连接时只尝试一次廉价读取，随后到达的请求体会让内核回 RST；
//! 连接 IO 释放时把 socket 交给共享的 lingering close 读掉在途数据。

use crate::protocol::linger::linger_close;
use std::io;
use std::pin::Pin;
use std::task::{Context, Poll};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::TcpStream;
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;

pub(crate) struct LingeringClose {
    stream: Option<TcpStream>,
    read_closed: bool,
    lingers: TaskTracker,
    cancel: CancellationToken,
}

impl LingeringClose {
    pub(crate) fn new(stream: TcpStream, lingers: TaskTracker, cancel: CancellationToken) -> Self {
        Self {
            stream: Some(stream),
            read_closed: false,
            lingers,
            cancel,
        }
    }

    fn stream(&mut self) -> Pin<&mut TcpStream> {
        Pin::new(self.stream.as_mut().expect("stream is present until drop"))
    }
}

impl Drop for LingeringClose {
    fn drop(&mut self) {
        let Some(stream) = self.stream.take() else {
            return;
        };
        if !self.read_closed {
            linger_close(stream, &self.lingers, &self.cancel);
        }
    }
}

impl AsyncRead for LingeringClose {
    fn poll_read(
        self: Pin<&mut Self>,
        context: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        let before = buf.filled().len();
        let polled = this.stream().poll_read(context, buf);
        if let Poll::Ready(result) = &polled {
            if result.is_err() || (buf.remaining() > 0 && buf.filled().len() == before) {
                this.read_closed = true;
            }
        }
        polled
    }
}

impl AsyncWrite for LingeringClose {
    fn poll_write(
        self: Pin<&mut Self>,
        context: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        self.get_mut().stream().poll_write(context, buf)
    }

    fn poll_write_vectored(
        self: Pin<&mut Self>,
        context: &mut Context<'_>,
        bufs: &[io::IoSlice<'_>],
    ) -> Poll<io::Result<usize>> {
        self.get_mut().stream().poll_write_vectored(context, bufs)
    }

    fn is_write_vectored(&self) -> bool {
        self.stream
            .as_ref()
            .is_some_and(|stream| stream.is_write_vectored())
    }

    fn poll_flush(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<io::Result<()>> {
        self.get_mut().stream().poll_flush(context)
    }

    fn poll_shutdown(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<io::Result<()>> {
        self.get_mut().stream().poll_shutdown(context)
    }
}
