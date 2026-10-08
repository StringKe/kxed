use super::deadline::armed;
use crate::protocol::write_timeout::record_write_timeout;
use std::future::Future;
use std::io;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::time::Sleep;

/// 对端停止读取时 hyper 卡在 socket 写上，不再 poll 响应体，permit 随响应体一直不释放；
/// 写持续无进展超过时限就让这次写失败，hyper 随之关闭连接并 drop 响应体。
pub(crate) struct WriteDeadline<IO> {
    inner: IO,
    timeout: Duration,
    stalled: Option<Pin<Box<Sleep>>>,
    upgraded: Arc<AtomicBool>,
}

impl<IO> WriteDeadline<IO> {
    pub(crate) fn new(inner: IO, timeout: Duration) -> Self {
        Self {
            inner,
            timeout,
            stalled: None,
            upgraded: Arc::new(AtomicBool::new(false)),
        }
    }

    /// 置位后写停滞计入 `protocol="websocket"`。
    pub(crate) fn upgraded(&self) -> Arc<AtomicBool> {
        self.upgraded.clone()
    }

    fn bound<T>(
        &mut self,
        context: &mut Context<'_>,
        polled: Poll<io::Result<T>>,
    ) -> Poll<io::Result<T>> {
        if polled.is_ready() {
            self.stalled = None;
            return polled;
        }
        let stalled = armed(&mut self.stalled, self.timeout);
        if stalled.as_mut().poll(context).is_pending() {
            return Poll::Pending;
        }
        self.stalled = None;
        let protocol = if self.upgraded.load(Ordering::Acquire) {
            "websocket"
        } else {
            "http"
        };
        record_write_timeout(protocol, "write");
        tracing::warn!(
            category = "io",
            status = "timeout",
            handler = "writer",
            protocol,
            lifecycle = "write",
            "peer did not accept output before the write idle deadline; closing the connection"
        );
        Poll::Ready(Err(io::Error::new(
            io::ErrorKind::TimedOut,
            "peer did not accept output before the write idle deadline",
        )))
    }
}

impl<IO: AsyncRead + Unpin> AsyncRead for WriteDeadline<IO> {
    fn poll_read(
        self: Pin<&mut Self>,
        context: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(&mut self.get_mut().inner).poll_read(context, buf)
    }
}

impl<IO: AsyncWrite + Unpin> AsyncWrite for WriteDeadline<IO> {
    fn poll_write(
        self: Pin<&mut Self>,
        context: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        let this = self.get_mut();
        let polled = Pin::new(&mut this.inner).poll_write(context, buf);
        this.bound(context, polled)
    }

    fn poll_write_vectored(
        self: Pin<&mut Self>,
        context: &mut Context<'_>,
        bufs: &[io::IoSlice<'_>],
    ) -> Poll<io::Result<usize>> {
        let this = self.get_mut();
        let polled = Pin::new(&mut this.inner).poll_write_vectored(context, bufs);
        this.bound(context, polled)
    }

    fn is_write_vectored(&self) -> bool {
        self.inner.is_write_vectored()
    }

    fn poll_flush(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        let polled = Pin::new(&mut this.inner).poll_flush(context);
        this.bound(context, polled)
    }

    fn poll_shutdown(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        let polled = Pin::new(&mut this.inner).poll_shutdown(context);
        this.bound(context, polled)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::accept::write_before_deadline;
    use crate::protocol::write_timeout::write_timeouts;
    use tokio::io::AsyncWriteExt;

    /// 计数器进程全局，lib 测试里只有这个用例写 `http/write`，所以 http 的不变断言能用相等。
    #[tokio::test(start_paused = true)]
    async fn a_stalled_write_is_counted_under_http_until_the_connection_is_upgraded() {
        let (peer, _unread) = tokio::io::duplex(1);
        let mut writer = WriteDeadline::new(peer, Duration::from_secs(5));
        let http = write_timeouts("http", "write");

        let error = writer.write_all(&[0; 2]).await.unwrap_err();

        assert_eq!(error.kind(), io::ErrorKind::TimedOut);
        assert!(write_timeouts("http", "write") > http);

        writer.upgraded().store(true, Ordering::Release);
        let http = write_timeouts("http", "write");
        let websocket = write_timeouts("websocket", "write");

        let written = write_before_deadline(writer.write_all(&[0; 1]), "websocket").await;

        assert!(
            matches!(&written, Some(Err(error)) if error.kind() == io::ErrorKind::TimedOut),
            "the write idle deadline fires before the 60s writer deadline"
        );
        assert!(write_timeouts("websocket", "write") > websocket);
        assert_eq!(write_timeouts("http", "write"), http);
    }
}
