use super::handler_deadline::HandlerClock;
use crate::protocol::write_timeout::record_write_timeout;
use crate::runtime::HttpTimeouts;
use axum::body::{Body, HttpBody};
use bytes::Bytes;
use http_body::{Frame, SizeHint};
use std::future::Future;
use std::io;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::time::Sleep;

/// 读请求体失败的框架原因。各 handler 对读 body 失败的映射不同（axum extractor 回 400），
/// 记下原因后由准入层统一改写成 408 或 413。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BodyFault {
    TimedOut = 1,
    TooLarge = 2,
    /// 流式 gRPC 的单条消息超过 `server.http.grpc.max_message_bytes`。
    MessageTooLarge = 3,
}

#[derive(Default)]
pub(crate) struct BodyFaultCell(AtomicU8);

impl BodyFaultCell {
    pub(super) fn record(&self, fault: BodyFault) {
        let _ = self
            .0
            .compare_exchange(0, fault as u8, Ordering::AcqRel, Ordering::Acquire);
    }

    pub(crate) fn get(&self) -> Option<BodyFault> {
        match self.0.load(Ordering::Acquire) {
            1 => Some(BodyFault::TimedOut),
            2 => Some(BodyFault::TooLarge),
            3 => Some(BodyFault::MessageTooLarge),
            _ => None,
        }
    }
}

/// handler 读请求体期间一直占着 request permit：空闲时限约束逐帧的停顿，总时限约束
/// 每帧都卡在空闲时限内的涓流发送。计时从 handler 第一次读取开始，不读 body 的 handler 不受约束。
/// 字节上限覆盖直接读 `Body` 流的 handler，extractor 另由 `DefaultBodyLimit` 约束。
pub(crate) struct DeadlineBody {
    inner: Body,
    timeouts: HttpTimeouts,
    max_bytes: u64,
    received: u64,
    idle: Option<Pin<Box<Sleep>>>,
    total: Option<Pin<Box<Sleep>>>,
    fault: Arc<BodyFaultCell>,
    clock: Arc<HandlerClock>,
}

impl DeadlineBody {
    pub(crate) fn new(
        inner: Body,
        timeouts: HttpTimeouts,
        max_bytes: usize,
        fault: Arc<BodyFaultCell>,
        clock: Arc<HandlerClock>,
    ) -> Self {
        Self {
            inner,
            timeouts,
            max_bytes: max_bytes as u64,
            received: 0,
            idle: None,
            total: None,
            fault,
            clock,
        }
    }

    fn fail(&mut self, fault: BodyFault) -> Poll<Option<Result<Frame<Bytes>, axum::Error>>> {
        self.clock.body_ready();
        self.fault.record(fault);
        self.idle = None;
        self.total = None;
        let error = match fault {
            BodyFault::TimedOut => io::Error::new(
                io::ErrorKind::TimedOut,
                "HTTP request body was not received before the read deadline",
            ),
            BodyFault::TooLarge | BodyFault::MessageTooLarge => io::Error::new(
                io::ErrorKind::InvalidData,
                "HTTP request body exceeds server.http.max_body_bytes",
            ),
        };
        Poll::Ready(Some(Err(axum::Error::new(error))))
    }
}

impl HttpBody for DeadlineBody {
    type Data = Bytes;
    type Error = axum::Error;

    fn poll_frame(
        self: Pin<&mut Self>,
        context: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Self::Data>, Self::Error>>> {
        let this = self.get_mut();
        if let Some(fault) = this.fault.get() {
            return this.fail(fault);
        }
        let total = armed(&mut this.total, this.timeouts.body_total);
        if total.as_mut().poll(context).is_ready() {
            return this.fail(BodyFault::TimedOut);
        }
        match Pin::new(&mut this.inner).poll_frame(context) {
            Poll::Pending => this.clock.body_pending(),
            Poll::Ready(frame) => {
                this.clock.body_ready();
                this.idle = None;
                if let Some(data) = frame
                    .as_ref()
                    .and_then(|frame| frame.as_ref().ok()?.data_ref())
                {
                    this.received = this.received.saturating_add(data.len() as u64);
                    if this.received > this.max_bytes {
                        return this.fail(BodyFault::TooLarge);
                    }
                }
                if frame.is_none() {
                    this.total = None;
                }
                return Poll::Ready(frame);
            }
        }
        let idle = armed(&mut this.idle, this.timeouts.body_idle);
        if idle.as_mut().poll(context).is_ready() {
            return this.fail(BodyFault::TimedOut);
        }
        Poll::Pending
    }

    fn is_end_stream(&self) -> bool {
        self.inner.is_end_stream()
    }

    fn size_hint(&self) -> SizeHint {
        self.inner.size_hint()
    }
}

impl Drop for DeadlineBody {
    fn drop(&mut self) {
        self.clock.body_ready();
    }
}

fn armed(slot: &mut Option<Pin<Box<Sleep>>>, timeout: Duration) -> &mut Pin<Box<Sleep>> {
    slot.get_or_insert_with(|| Box::pin(tokio::time::sleep(timeout)))
}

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
