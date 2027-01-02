//! 服务端先结束连接时，写端关闭后短暂读掉对端仍在发送的数据（RFC 9112 §9.6 的 lingering close）。
//! 带着未读数据关闭 socket 会让内核回 RST，对端可能在读到已写出的响应或尾帧之前就把它丢弃。
//! HTTP（含升级后的 WebSocket）与业务 TCP 共用这里的进程级名额、停机 tracker 与取消信号。

use std::fmt::Write as _;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::{Semaphore, SemaphorePermit};
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;

/// 只覆盖已在路上的数据；对端持续发送时到点照常关闭，不为它无限占用 socket。
pub(crate) const LINGER_TIME: Duration = Duration::from_secs(1);
const LINGER_BYTES: usize = 1024 * 1024;

/// 收尾 task 持有 socket，归入 `lingers` tracker 并受 `cancel` 控制：停机在 HTTP drain 窗口内等它结束。
/// `cancel` 触发后拒绝新建收尾任务并立即关闭在途 socket，停机返回前归还全部 socket 与名额。
pub(crate) fn linger_close(stream: TcpStream, lingers: &TaskTracker, cancel: &CancellationToken) {
    if tokio::runtime::Handle::try_current().is_err() || cancel.is_cancelled() {
        return;
    }
    if let Some(permit) = LINGER.try_admit() {
        lingers.spawn(linger(stream, permit, cancel.clone()));
    }
}

/// 收尾 task 的进程级名额：连接风暴时每个 task 最多占 socket 与栈 1 秒，无名额时直接关闭，不排队。
const LINGER_CAPACITY: usize = 256;
static LINGER: LingerBudget = LingerBudget::new(LINGER_CAPACITY);
#[cfg(test)]
static CANCELLED: AtomicU64 = AtomicU64::new(0);

#[cfg(test)]
pub(crate) fn cancelled_lingers() -> u64 {
    CANCELLED.load(Ordering::Relaxed)
}

struct LingerBudget {
    capacity: usize,
    slots: Semaphore,
    skips: AtomicU64,
}

impl LingerBudget {
    const fn new(capacity: usize) -> Self {
        Self {
            capacity,
            slots: Semaphore::const_new(capacity),
            skips: AtomicU64::new(0),
        }
    }

    fn try_admit(&'static self) -> Option<SemaphorePermit<'static>> {
        match self.slots.try_acquire() {
            Ok(permit) => Some(permit),
            Err(_) => {
                self.skips.fetch_add(1, Ordering::Relaxed);
                None
            }
        }
    }
}

pub(crate) fn render_linger_metrics(output: &mut String) {
    let _ = writeln!(
        output,
        "# HELP kxed_http_linger_connections Closed connections still draining unread peer input."
    );
    let _ = writeln!(output, "# TYPE kxed_http_linger_connections gauge");
    let active = LINGER.capacity - LINGER.slots.available_permits();
    let _ = writeln!(output, "kxed_http_linger_connections {active}");
    let _ = writeln!(
        output,
        "# HELP kxed_http_linger_skip_total Connections closed without lingering because the linger capacity was full."
    );
    let _ = writeln!(output, "# TYPE kxed_http_linger_skip_total counter");
    let skips = LINGER.skips.load(Ordering::Relaxed);
    let _ = writeln!(output, "kxed_http_linger_skip_total {skips}");
}

async fn linger(
    mut stream: TcpStream,
    _permit: SemaphorePermit<'static>,
    cancel: CancellationToken,
) {
    let drain = async {
        let _ = stream.shutdown().await;
        let _ = tokio::time::timeout(LINGER_TIME, async {
            let mut buffer = vec![0_u8; 8 * 1024].into_boxed_slice();
            let mut drained = 0;
            while drained < LINGER_BYTES {
                match stream.read(&mut buffer).await {
                    Ok(0) | Err(_) => return,
                    Ok(read) => drained += read,
                }
            }
        })
        .await;
    };
    tokio::select! {
        biased;
        () = cancel.cancelled() => {
            #[cfg(test)]
            CANCELLED.fetch_add(1, Ordering::Relaxed);
        }
        () = drain => {}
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
        assert_eq!(BUDGET.skips.load(Ordering::Relaxed), 2);
        drop(first);
        assert!(BUDGET.try_admit().is_some());
        assert_eq!(BUDGET.skips.load(Ordering::Relaxed), 2);
    }
}
