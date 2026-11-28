//! Task 与业务写者共用一个 SQLite 文件时的让锁：写锁只有一把，Task 的批次连续提交会让业务写者一直拿不到。

use super::GROUP_LIMIT;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

/// 共享 SQLite 文件模式下连续持锁满一个时间片（2ms）后主动让出等长空闲窗口，使处于 busy handler 退避睡眠中的外部写者唤醒时能够取得写锁。
const SLICE: Duration = Duration::from_millis(2);
pub(super) const GAP: Duration = Duration::from_millis(2);
/// 一批写入持锁的上限，按最近每条写入的耗时折算成条数。
const MAX_HOLD: Duration = Duration::from_millis(2);

/// 一次连续持锁的起点：队列排空 drain 退出，或让出间隙之后重新计时。
pub(super) struct Run(Instant);

impl Run {
    pub(super) fn start() -> Self {
        Self(Instant::now())
    }
}

/// 只有声明了与业务库共用文件的 store 才让锁：独占文件上没有别的写者，让出的间隙是白白损失的吞吐。
#[derive(Default)]
pub(super) struct Fair {
    shared: AtomicBool,
    write_nanos: AtomicU64,
}

impl Fair {
    pub(super) fn share(&self) {
        self.shared.store(true, Ordering::Release);
    }

    /// 取最近几批每条写入耗时的滑动平均，它决定 `batch_limit` 的条数。
    pub(super) fn applied(&self, writes: usize, elapsed: Duration) {
        if writes == 0 {
            return;
        }
        let sample = (elapsed.as_nanos() / writes as u128) as u64;
        let known = self.write_nanos.load(Ordering::Relaxed);
        let next = if known == 0 {
            sample
        } else {
            (known * 7 + sample) / 8
        };
        self.write_nanos.store(next, Ordering::Relaxed);
    }

    pub(super) fn batch_limit(&self) -> usize {
        if !self.shared.load(Ordering::Acquire) {
            return GROUP_LIMIT;
        }
        let each = self.write_nanos.load(Ordering::Relaxed).max(1);
        ((MAX_HOLD.as_nanos() as u64 / each) as usize).clamp(1, GROUP_LIMIT)
    }

    /// 已连续持锁满一个时间片时返回要让出的时长，调用方睡完后重新开始计时。
    pub(super) fn gap(&self, run: &Run) -> Option<Duration> {
        (self.shared.load(Ordering::Acquire) && run.0.elapsed() >= SLICE).then_some(GAP)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_exclusive_file_is_never_throttled() {
        let fair = Fair::default();
        fair.applied(4, Duration::from_millis(40));
        let run = Run(Instant::now() - SLICE * 4);
        assert_eq!(fair.batch_limit(), GROUP_LIMIT);
        assert_eq!(fair.gap(&run), None);
    }

    #[test]
    fn a_shared_file_caps_the_hold_of_one_batch_and_slices_a_long_run() {
        let fair = Fair::default();
        fair.share();
        fair.applied(4, MAX_HOLD * 2);
        assert_eq!(fair.batch_limit(), 2);
        assert_eq!(fair.gap(&Run(Instant::now())), None);
        assert_eq!(fair.gap(&Run(Instant::now() - SLICE * 2)), Some(GAP));
    }

    #[test]
    fn one_slow_write_still_makes_progress() {
        let fair = Fair::default();
        fair.share();
        fair.applied(1, MAX_HOLD * 10);
        assert_eq!(fair.batch_limit(), 1);
    }
}
