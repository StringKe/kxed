//! 应用读到的当前时间。没有测试改动时等于系统时钟；`testing::TestClock` 可以把它前移、回拨或冻结。
//! 只影响应用侧的判断；Task 存储的延迟到期经 testing 装饰层跟随，租约与保留期、Redis 与数据库服务端仍按各自的时钟。

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{PoisonError, RwLock};
use std::time::{Instant, SystemTime};

static SHIFTED: AtomicBool = AtomicBool::new(false);
static SHIFT: RwLock<Option<Shift>> = RwLock::new(None);

/// `at` 是 `real` 这一刻对应的应用时间；`real_wall` 与 `real` 同时采样，用来把偏移换算到单调时钟。
#[derive(Clone, Copy)]
struct Shift {
    real: Instant,
    real_wall: SystemTime,
    at: SystemTime,
    frozen: bool,
}

/// 应用的当前墙钟时间，判断签名、token 与会话是否过期时用它。
pub fn now() -> SystemTime {
    match current() {
        Some(shift) => shift.now(),
        None => SystemTime::now(),
    }
}

/// 应用当前墙钟对应的 Unix 毫秒时间戳（`i64`），受 `testing::TestClock` 偏移影响。
pub fn now_unix_ms_i64() -> i64 {
    now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .and_then(|elapsed| i64::try_from(elapsed.as_millis()).ok())
        .unwrap_or(i64::MAX)
}

/// 与 [`now`] 同一偏移的单调时刻，进程内的限流计数用它。
pub fn instant() -> Instant {
    match current() {
        Some(shift) => shift.instant(),
        None => Instant::now(),
    }
}

impl Shift {
    fn now(&self) -> SystemTime {
        if self.frozen {
            return self.at;
        }
        let elapsed = self.real.elapsed();
        self.at.checked_add(elapsed).unwrap_or(self.at)
    }

    fn instant(&self) -> Instant {
        let base = if self.frozen {
            self.real
        } else {
            Instant::now()
        };
        match self.at.duration_since(self.real_wall) {
            Ok(ahead) => base.checked_add(ahead).unwrap_or(base),
            Err(behind) => base.checked_sub(behind.duration()).unwrap_or(base),
        }
    }
}

fn current() -> Option<Shift> {
    if !SHIFTED.load(Ordering::Acquire) {
        return None;
    }
    *SHIFT.read().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(any(test, feature = "testing"))]
pub(crate) fn shift_to(at: SystemTime, frozen: bool) {
    let shift = Shift {
        real: Instant::now(),
        real_wall: SystemTime::now(),
        at,
        frozen,
    };
    *SHIFT.write().unwrap_or_else(PoisonError::into_inner) = Some(shift);
    SHIFTED.store(true, Ordering::Release);
}

#[cfg(any(test, feature = "testing"))]
pub(crate) fn is_frozen() -> bool {
    current().is_some_and(|shift| shift.frozen)
}

#[cfg(any(test, feature = "testing"))]
pub(crate) fn reset() {
    SHIFTED.store(false, Ordering::Release);
    *SHIFT.write().unwrap_or_else(PoisonError::into_inner) = None;
}
