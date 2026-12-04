//! 自写同步结构的原子与锁入口：`cfg(kxed_loom)` 下换成 loom 实现，模型才能穷举线程交错。
//! 普通构建仍是 std 原子与 parking_lot 的锁，类型与行为不变。

#[cfg(kxed_loom)]
pub(crate) use loom::sync::atomic;
#[cfg(not(kxed_loom))]
pub(crate) use std::sync::atomic;

#[cfg(all(kxed_loom, any(feature = "fabric", feature = "presence")))]
pub(crate) use loom_locks::Mutex;
#[cfg(all(kxed_loom, feature = "fabric"))]
pub(crate) use loom_locks::RwLock;
#[cfg(all(not(kxed_loom), any(feature = "fabric", feature = "presence")))]
pub(crate) use parking_lot::Mutex;
#[cfg(all(not(kxed_loom), feature = "fabric"))]
pub(crate) use parking_lot::RwLock;

#[cfg(all(kxed_loom, any(feature = "fabric", feature = "presence")))]
pub(crate) use loom::sync::MutexGuard;
#[cfg(all(not(kxed_loom), any(feature = "fabric", feature = "presence")))]
pub(crate) use parking_lot::MutexGuard;

#[cfg(all(kxed_loom, any(feature = "fabric", feature = "presence")))]
mod loom_locks {
    /// loom 的 `lock` 返回 `LockResult`，这里折成与 parking_lot 同形的直接返回 guard。
    pub(crate) struct Mutex<T>(loom::sync::Mutex<T>);

    impl<T> Mutex<T> {
        pub(crate) fn new(value: T) -> Self {
            Self(loom::sync::Mutex::new(value))
        }

        pub(crate) fn lock(&self) -> loom::sync::MutexGuard<'_, T> {
            self.0.lock().expect("loom mutex never poisons")
        }

        #[cfg(feature = "fabric")]
        pub(crate) fn get_mut(&mut self) -> &mut T {
            self.0.get_mut().expect("loom mutex never poisons")
        }
    }

    impl<T: Default> Default for Mutex<T> {
        fn default() -> Self {
            Self::new(T::default())
        }
    }

    #[cfg(feature = "fabric")]
    pub(crate) struct RwLock<T>(loom::sync::RwLock<T>);

    #[cfg(feature = "fabric")]
    impl<T> RwLock<T> {
        pub(crate) fn new(value: T) -> Self {
            Self(loom::sync::RwLock::new(value))
        }

        pub(crate) fn read(&self) -> loom::sync::RwLockReadGuard<'_, T> {
            self.0.read().expect("loom rwlock never poisons")
        }

        pub(crate) fn write(&self) -> loom::sync::RwLockWriteGuard<'_, T> {
            self.0.write().expect("loom rwlock never poisons")
        }
    }

    #[cfg(feature = "fabric")]
    impl<T: Default> Default for RwLock<T> {
        fn default() -> Self {
            Self::new(T::default())
        }
    }
}
