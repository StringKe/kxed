use crate::clock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime};

/// 测试里控制 [`crate::clock::now`] 的句柄：前移、跳到指定时刻或冻结，丢弃时回到系统时钟。
/// 时钟是进程级的，同一进程同一时刻只用一个；它不改 tokio 定时器，也不改 Task 租约、保留期与数据库服务端的时钟；延迟 Task 与重试退避的到期随它前移，Cron 补跑经 `TestApp::sync_cron_clock` 跟随。
#[must_use = "dropping a TestClock returns the app to the system clock"]
#[derive(Debug, Default)]
pub struct TestClock {
    changed: AtomicBool,
}

impl TestClock {
    pub fn new() -> Self {
        Self::default()
    }

    /// 应用此刻读到的时间，与 `ctx.now()` 相同。
    pub fn now(&self) -> SystemTime {
        clock::now()
    }

    /// 前移 `by`；冻结中的时钟前移后仍冻结。
    pub fn travel(&self, by: Duration) {
        let now = clock::now();
        self.travel_to(now.checked_add(by).unwrap_or(now));
    }

    /// 跳到 `at`，可以早于现在；冻结中的时钟跳过去后仍冻结。
    pub fn travel_to(&self, at: SystemTime) {
        self.changed.store(true, Ordering::Release);
        clock::shift_to(at, clock::is_frozen());
    }

    /// 停在此刻并返回这个时刻，之后只有 `travel`、`travel_to` 能让它变化。
    pub fn freeze(&self) -> SystemTime {
        let at = clock::now();
        self.changed.store(true, Ordering::Release);
        clock::shift_to(at, true);
        at
    }

    /// 回到系统时钟并解除冻结。
    pub fn travel_back(&self) {
        if self.changed.swap(false, Ordering::AcqRel) {
            clock::reset();
        }
    }
}

impl Drop for TestClock {
    fn drop(&mut self) {
        self.travel_back();
    }
}
