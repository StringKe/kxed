use std::future::Future;
use std::time::Duration;
use tokio::time::Instant;

/// 远小于任何读期限，只为让 IO driver 在判定空闲前再取一轮就绪事件。
pub const READ_DEADLINE_RECHECK: Duration = Duration::from_millis(100);

/// 期限到期后同一个读 future 再等 `READ_DEADLINE_RECHECK`：Linux 上被 stop 信号停住的进程 SIGCONT 后首次 `epoll_wait`
/// 返回 EINTR，tokio driver 这一轮不派发就绪事件就处理过期计时器，冻结期间已进内核缓冲的数据会被误判为空闲。
pub async fn read_before_deadline<F: Future>(deadline: Instant, read: F) -> Option<F::Output> {
    let mut read = std::pin::pin!(read);
    if let Ok(output) = tokio::time::timeout_at(deadline, &mut read).await {
        return Some(output);
    }
    tokio::time::timeout(READ_DEADLINE_RECHECK, read).await.ok()
}
