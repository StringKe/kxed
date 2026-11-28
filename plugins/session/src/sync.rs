//! 自写同步结构的同步原语入口：`cfg(kxed_loom)` 下换成 loom 的实现，模型才能穷举线程交错。
//! loom 的类型只能在 `loom::model` 里使用，这个 cfg 只给 `cargo xtask loom` 编译。

use std::sync::PoisonError;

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
