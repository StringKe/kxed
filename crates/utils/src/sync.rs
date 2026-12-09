//! 全仓自写同步结构的 `std::sync` / `loom::sync` 适配入口：`cfg(kxed_loom)` 下换成 loom 实现，模型才能穷举线程交错；
//! 普通构建使用 `std::sync`，统一吞掉中毒错误并支持 `const fn new`。

use std::sync::PoisonError;
use std::time::Duration;

#[cfg(kxed_loom)]
pub use loom::sync::atomic;
#[cfg(not(kxed_loom))]
pub use std::sync::atomic;

/// 获取 `std::sync::Mutex` 锁；若锁因持有线程 panic 而中毒，按未中毒恢复内部值。
pub fn lock_ignoring_poison<T>(mutex: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(not(kxed_loom))]
type MutexInner<T> = std::sync::Mutex<T>;
#[cfg(kxed_loom)]
type MutexInner<T> = loom::sync::Mutex<T>;

#[cfg(not(kxed_loom))]
pub type MutexGuard<'a, T> = std::sync::MutexGuard<'a, T>;
#[cfg(kxed_loom)]
pub type MutexGuard<'a, T> = loom::sync::MutexGuard<'a, T>;

/// 与 `std::sync::Mutex` 同形的锁：`lock()` 直接给出 guard，中毒按无中毒处理。
pub struct Mutex<T>(MutexInner<T>);

impl<T> Mutex<T> {
    #[cfg(not(kxed_loom))]
    pub const fn new(value: T) -> Self {
        Self(std::sync::Mutex::new(value))
    }

    #[cfg(kxed_loom)]
    pub fn new(value: T) -> Self {
        Self(loom::sync::Mutex::new(value))
    }

    pub fn lock(&self) -> MutexGuard<'_, T> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl<T: Default> Default for Mutex<T> {
    fn default() -> Self {
        Self::new(T::default())
    }
}

/// 便捷取锁函数，与 [`Mutex::lock`] 等价。
pub fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock()
}

#[cfg(not(kxed_loom))]
type RwLockInner<T> = std::sync::RwLock<T>;
#[cfg(kxed_loom)]
type RwLockInner<T> = loom::sync::RwLock<T>;

#[cfg(not(kxed_loom))]
pub type RwLockReadGuard<'a, T> = std::sync::RwLockReadGuard<'a, T>;
#[cfg(kxed_loom)]
pub type RwLockReadGuard<'a, T> = loom::sync::RwLockReadGuard<'a, T>;

#[cfg(not(kxed_loom))]
pub type RwLockWriteGuard<'a, T> = std::sync::RwLockWriteGuard<'a, T>;
#[cfg(kxed_loom)]
pub type RwLockWriteGuard<'a, T> = loom::sync::RwLockWriteGuard<'a, T>;

/// 与 `std::sync::RwLock` 同形的锁：`read()`/`write()` 直接给出 guard，中毒按无中毒处理。
pub struct RwLock<T>(RwLockInner<T>);

impl<T> RwLock<T> {
    #[cfg(not(kxed_loom))]
    pub const fn new(value: T) -> Self {
        Self(std::sync::RwLock::new(value))
    }

    #[cfg(kxed_loom)]
    pub fn new(value: T) -> Self {
        Self(loom::sync::RwLock::new(value))
    }

    pub fn read(&self) -> RwLockReadGuard<'_, T> {
        self.0.read().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn write(&self) -> RwLockWriteGuard<'_, T> {
        self.0.write().unwrap_or_else(PoisonError::into_inner)
    }
}

impl<T: Default> Default for RwLock<T> {
    fn default() -> Self {
        Self::new(T::default())
    }
}

#[cfg(not(kxed_loom))]
type CondvarInner = std::sync::Condvar;
#[cfg(kxed_loom)]
type CondvarInner = loom::sync::Condvar;

/// 与 `std::sync::Condvar` 同形：等待到条件成立或超时，返回是否已超时。
pub struct Condvar(CondvarInner);

impl Condvar {
    #[cfg(not(kxed_loom))]
    pub const fn new() -> Self {
        Self(std::sync::Condvar::new())
    }

    #[cfg(kxed_loom)]
    pub fn new() -> Self {
        Self(loom::sync::Condvar::new())
    }

    pub fn notify_all(&self) {
        self.0.notify_all();
    }

    /// loom 的 `wait_timeout` 忽略时长，只在唤醒后返回；模型因此只验证停止信号不丢唤醒。
    pub fn wait_timeout_while<'a, T>(
        &self,
        guard: MutexGuard<'a, T>,
        timeout: Duration,
        condition: impl FnMut(&mut T) -> bool,
    ) -> (MutexGuard<'a, T>, bool) {
        #[cfg(not(kxed_loom))]
        {
            let (guard, timed_out) = self
                .0
                .wait_timeout_while(guard, timeout, condition)
                .unwrap_or_else(PoisonError::into_inner);
            (guard, timed_out.timed_out())
        }
        #[cfg(kxed_loom)]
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

impl Default for Condvar {
    fn default() -> Self {
        Self::new()
    }
}
