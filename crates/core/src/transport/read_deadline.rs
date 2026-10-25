use std::future::Future;
use std::time::Duration;
use tokio::time::Instant;

/// 期限到期后复查的上限；只为让 IO driver 在判定空闲前再取一轮就绪事件，用不着更长。
pub const READ_DEADLINE_RECHECK: Duration = Duration::from_millis(100);

/// 复查时长取 `READ_DEADLINE_RECHECK` 与期限十分之一中较小的一个，短期限（如 100ms 的首帧期限）不会因复查被拉长一倍。
pub fn read_deadline_recheck(period: Duration) -> Duration {
    READ_DEADLINE_RECHECK.min(period / 10)
}

/// `period` 是 `deadline` 所代表的期限长度，期限到期后同一个读 future 再等 [`READ_DEADLINE_RECHECK`] 与期限十分之一中较小的时长：Linux 上被 stop 信号停住的进程
/// SIGCONT 后首次 `epoll_wait` 返回 EINTR，tokio driver 这一轮不派发就绪事件就处理过期计时器，冻结期间已进内核缓冲的数据会被误判为空闲。
/// 进入时已过期只 poll 一次不复查，否则固定期限（TCP 首帧）会被每次读到的残帧无限顺延。
pub async fn read_before_deadline<F: Future>(
    deadline: Instant,
    period: Duration,
    read: F,
) -> Option<F::Output> {
    let expired_on_entry = Instant::now() >= deadline;
    let mut read = std::pin::pin!(read);
    if let Ok(output) = tokio::time::timeout_at(deadline, &mut read).await {
        return Some(output);
    }
    if expired_on_entry {
        return None;
    }
    tokio::time::timeout(read_deadline_recheck(period), read)
        .await
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_recheck_is_at_most_a_tenth_of_the_period() {
        let cases = [(60_000, 100), (1_000, 100), (100, 10), (50, 5)];
        for (period, recheck) in cases {
            let period = Duration::from_millis(period);
            assert_eq!(
                read_deadline_recheck(period),
                Duration::from_millis(recheck),
                "{period:?}"
            );
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_short_deadline_is_extended_by_a_tenth_only() {
        let period = Duration::from_millis(100);
        let started = Instant::now();
        let read = read_before_deadline(started + period, period, std::future::pending::<()>());
        assert_eq!(read.await, None);
        assert_eq!(started.elapsed(), period + period / 10);
    }

    #[tokio::test(start_paused = true)]
    async fn a_read_ready_within_the_recheck_still_counts() {
        let period = Duration::from_millis(100);
        let started = Instant::now();
        let ready_at = started + period + period / 20;
        let read =
            read_before_deadline(started + period, period, tokio::time::sleep_until(ready_at));
        assert_eq!(read.await, Some(()));
    }

    #[tokio::test(start_paused = true)]
    async fn a_deadline_already_past_on_entry_gets_no_recheck() {
        let period = Duration::from_millis(100);
        let started = Instant::now();
        let deadline = started - period;
        let read = read_before_deadline(deadline, period, std::future::pending::<()>());
        assert_eq!(read.await, None);
        assert_eq!(started.elapsed(), Duration::ZERO);
    }

    #[tokio::test(start_paused = true)]
    async fn a_ready_read_still_counts_when_the_deadline_is_already_past() {
        let period = Duration::from_millis(100);
        let deadline = Instant::now() - period;
        let read = read_before_deadline(deadline, period, std::future::ready(()));
        assert_eq!(read.await, Some(()));
    }
}
