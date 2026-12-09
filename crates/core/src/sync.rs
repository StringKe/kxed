//! 全仓自写同步结构的原子与 `parking_lot` / `loom` 锁入口：底层 `atomic` 与 `std_locks` 复用 `kxed_utils::sync`。

pub use kxed_utils::sync as std_locks;
pub use kxed_utils::sync::{atomic, lock_ignoring_poison};

#[cfg(kxed_loom)]
pub use loom::sync::{MutexGuard, RwLockReadGuard, RwLockWriteGuard};
#[cfg(kxed_loom)]
pub use loom_locks::{Mutex, RwLock};
#[cfg(not(kxed_loom))]
pub use parking_lot::{Mutex, MutexGuard, RwLock, RwLockReadGuard, RwLockWriteGuard};

#[cfg(kxed_loom)]
mod loom_locks {
    /// loom 的 `lock` 返回 `LockResult`，这里折成与 `parking_lot` 同形的直接返回 guard。
    pub struct Mutex<T>(loom::sync::Mutex<T>);

    impl<T> Mutex<T> {
        pub fn new(value: T) -> Self {
            Self(loom::sync::Mutex::new(value))
        }

        pub fn lock(&self) -> loom::sync::MutexGuard<'_, T> {
            self.0.lock().expect("loom mutex never poisons")
        }

        pub fn get_mut(&mut self) -> &mut T {
            self.0.get_mut().expect("loom mutex never poisons")
        }
    }

    impl<T: Default> Default for Mutex<T> {
        fn default() -> Self {
            Self::new(T::default())
        }
    }

    pub struct RwLock<T>(loom::sync::RwLock<T>);

    impl<T> RwLock<T> {
        pub fn new(value: T) -> Self {
            Self(loom::sync::RwLock::new(value))
        }

        pub fn read(&self) -> loom::sync::RwLockReadGuard<'_, T> {
            self.0.read().expect("loom rwlock never poisons")
        }

        pub fn write(&self) -> loom::sync::RwLockWriteGuard<'_, T> {
            self.0.write().expect("loom rwlock never poisons")
        }
    }

    impl<T: Default> Default for RwLock<T> {
        fn default() -> Self {
            Self::new(T::default())
        }
    }
}
