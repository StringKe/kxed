#![cfg_attr(not(feature = "templates-autoreload"), allow(dead_code))]

//! 自写同步结构的同步原语入口：`cfg(kxed_loom)` 下换成 loom 的实现，模型才能穷举线程交错。
//! loom 的类型只能在 `loom::model` 里使用，这个 cfg 只给 `cargo xtask loom` 编译。

use std::sync::PoisonError;
use std::time::Duration;

#[cfg(all(kxed_loom, test))]
pub(crate) use loom::sync::atomic;
#[cfg(not(all(kxed_loom, test)))]
pub(crate) use std::sync::atomic;

/// 与 `std::sync::Mutex` 同形的锁：`lock()` 直接给出 guard，中毒按无中毒处理。
pub(crate) struct Mutex<T>(Lock<T>);

#[cfg(not(all(kxed_loom, test)))]
type Lock<T> = std::sync::Mutex<T>;
#[cfg(all(kxed_loom, test))]
type Lock<T> = loom::sync::Mutex<T>;

#[cfg(not(all(kxed_loom, test)))]
pub(crate) type MutexGuard<'a, T> = std::sync::MutexGuard<'a, T>;
#[cfg(all(kxed_loom, test))]
pub(crate) type MutexGuard<'a, T> = loom::sync::MutexGuard<'a, T>;

impl<T> Mutex<T> {
    #[cfg(not(all(kxed_loom, test)))]
    pub(crate) const fn new(value: T) -> Self {
        Self(std::sync::Mutex::new(value))
    }

    #[cfg(all(kxed_loom, test))]
    pub(crate) fn new(value: T) -> Self {
        Self(loom::sync::Mutex::new(value))
    }

    pub(crate) fn lock(&self) -> MutexGuard<'_, T> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl<T: Default> Default for Mutex<T> {
    fn default() -> Self {
        Self::new(T::default())
    }
}

/// 与 `std::sync::Condvar` 同形：等待到条件成立或超时，返回是否已超时。
pub(crate) struct Condvar(CondvarInner);

#[cfg(not(all(kxed_loom, test)))]
type CondvarInner = std::sync::Condvar;
#[cfg(all(kxed_loom, test))]
type CondvarInner = loom::sync::Condvar;

impl Condvar {
    #[cfg(not(all(kxed_loom, test)))]
    pub(crate) const fn new() -> Self {
        Self(std::sync::Condvar::new())
    }

    #[cfg(all(kxed_loom, test))]
    pub(crate) fn new() -> Self {
        Self(loom::sync::Condvar::new())
    }

    pub(crate) fn notify_all(&self) {
        self.0.notify_all();
    }

    /// loom 的 `wait_timeout` 忽略时长，只在唤醒后返回；模型因此只验证停止信号不丢唤醒。
    pub(crate) fn wait_timeout_while<'a, T>(
        &self,
        guard: MutexGuard<'a, T>,
        timeout: Duration,
        condition: impl FnMut(&mut T) -> bool,
    ) -> (MutexGuard<'a, T>, bool) {
        #[cfg(not(all(kxed_loom, test)))]
        {
            let (guard, timed_out) = self
                .0
                .wait_timeout_while(guard, timeout, condition)
                .unwrap_or_else(PoisonError::into_inner);
            (guard, timed_out.timed_out())
        }
        #[cfg(all(kxed_loom, test))]
        {
            let mut guard = guard;
            let mut condition = condition;
            while condition(&mut *guard) {
                let (next, timed_out) = self
                    .0
                    .wait_timeout(guard, timeout)
                    .unwrap_or_else(PoisonError::into_inner);
                guard = next;
                if timed_out.timed_out() {
                    return (guard, true);
                }
            }
            (guard, false)
        }
    }
}
