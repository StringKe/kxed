//! 关闭连接前短暂读掉对端仍在发送的数据（RFC 9112 §9.6 的 lingering close）。
//! hyper 在请求体未读完就结束连接时只尝试一次廉价读取，随后到达的请求体会让内核回 RST，
//! 对端可能在读到已写出的响应之前就把它丢弃。

use std::fmt::Write as _;
use std::io;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::task::{Context, Poll};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, ReadBuf};
use tokio::net::TcpStream;
use tokio::sync::{Semaphore, SemaphorePermit};

/// 只覆盖已在路上的数据；对端持续发送时到点照常关闭，不为它无限占用 socket。
const LINGER_TIME: Duration = Duration::from_secs(1);
const LINGER_BYTES: usize = 1024 * 1024;

pub(crate) struct LingeringClose {
    stream: Option<TcpStream>,
    read_closed: bool,
}

impl LingeringClose {
    pub(crate) fn new(stream: TcpStream) -> Self {
        Self {
            stream: Some(stream),
            read_closed: false,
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
        if self.read_closed {
            return;
        }
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            return;
        };
        if let Some(permit) = LINGER.try_admit() {
            runtime.spawn(linger(stream, permit));
        }
    }
}

/// 收尾 task 的进程级名额：连接风暴时每个 task 最多占 socket 与栈 1 秒，无名额时直接关闭，不排队。
const LINGER_CAPACITY: usize = 256;
static LINGER: LingerBudget = LingerBudget::new(LINGER_CAPACITY);

struct LingerBudget {
    capacity: usize,
    slots: Semaphore,
    skipped: AtomicU64,
}

impl LingerBudget {
    const fn new(capacity: usize) -> Self {
        Self {
            capacity,
            slots: Semaphore::const_new(capacity),
            skipped: AtomicU64::new(0),
        }
    }

    fn try_admit(&'static self) -> Option<SemaphorePermit<'static>> {
        match self.slots.try_acquire() {
            Ok(permit) => Some(permit),
            Err(_) => {
                self.skipped.fetch_add(1, Ordering::Relaxed);
                None
            }
        }
    }
}

pub(crate) fn render_linger_metrics(output: &mut String) {
    let _ = writeln!(output, "# TYPE kxed_http_linger_active gauge");
    let active = LINGER.capacity - LINGER.slots.available_permits();
    let _ = writeln!(output, "kxed_http_linger_active {active}");
    let _ = writeln!(output, "# TYPE kxed_http_linger_skipped_total counter");
    let skipped = LINGER.skipped.load(Ordering::Relaxed);
    let _ = writeln!(output, "kxed_http_linger_skipped_total {skipped}");
}

async fn linger(mut stream: TcpStream, _permit: SemaphorePermit<'static>) {
    let _ = stream.shutdown().await;
    let _ = tokio::time::timeout(LINGER_TIME, async {
        let mut buffer = [0_u8; 8 * 1024];
        let mut drained = 0;
        while drained < LINGER_BYTES {
            match stream.read(&mut buffer).await {
                Ok(0) | Err(_) => return,
                Ok(read) => drained += read,
            }
        }
    })
    .await;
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

#[cfg(test)]
mod tests {
    use super::*;

    static BUDGET: LingerBudget = LingerBudget::new(2);

    #[test]
    fn exhausted_budget_drops_immediately_and_counts() {
        let first = BUDGET.try_admit().expect("first slot");
        let _second = BUDGET.try_admit().expect("second slot");
        assert!(BUDGET.try_admit().is_none());
        assert!(BUDGET.try_admit().is_none());
        assert_eq!(BUDGET.skipped.load(Ordering::Relaxed), 2);
        drop(first);
        assert!(BUDGET.try_admit().is_some());
        assert_eq!(BUDGET.skipped.load(Ordering::Relaxed), 2);
    }
}
