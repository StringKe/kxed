//! 自写同步结构的同步原语入口：`cfg(kxed_loom)` 下换成 loom 的实现，模型才能穷举线程交错。
//! loom 的类型只能在 `loom::model` 里使用，这个 cfg 只给 `cargo xtask loom` 编译。

use std::sync::PoisonError;

#[cfg(all(kxed_loom, test))]
pub(crate) use loom::sync::atomic;
#[cfg(not(all(kxed_loom, test)))]
pub(crate) use std::sync::atomic;

/// 与 `std::sync::RwLock` 同形的锁：`read()`/`write()` 直接给出 guard，中毒按无中毒处理。
pub(crate) struct RwLock<T>(Lock<T>);

#[cfg(not(all(kxed_loom, test)))]
type Lock<T> = std::sync::RwLock<T>;
#[cfg(all(kxed_loom, test))]
type Lock<T> = loom::sync::RwLock<T>;

#[cfg(not(all(kxed_loom, test)))]
pub(crate) type RwLockReadGuard<'a, T> = std::sync::RwLockReadGuard<'a, T>;
#[cfg(all(kxed_loom, test))]
pub(crate) type RwLockReadGuard<'a, T> = loom::sync::RwLockReadGuard<'a, T>;

#[cfg(not(all(kxed_loom, test)))]
pub(crate) type RwLockWriteGuard<'a, T> = std::sync::RwLockWriteGuard<'a, T>;
#[cfg(all(kxed_loom, test))]
pub(crate) type RwLockWriteGuard<'a, T> = loom::sync::RwLockWriteGuard<'a, T>;

impl<T> RwLock<T> {
    #[cfg(not(all(kxed_loom, test)))]
    pub(crate) const fn new(value: T) -> Self {
        Self(std::sync::RwLock::new(value))
    }

    #[cfg(all(kxed_loom, test))]
    pub(crate) fn new(value: T) -> Self {
        Self(loom::sync::RwLock::new(value))
    }

    pub(crate) fn read(&self) -> RwLockReadGuard<'_, T> {
        self.0.read().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn write(&self) -> RwLockWriteGuard<'_, T> {
        self.0.write().unwrap_or_else(PoisonError::into_inner)
    }
}
