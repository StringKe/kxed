//! 自写同步结构的原语入口：`cfg(kxed_loom)` 下换成 loom 的实现，模型才能穷举线程交错。
//! loom 的类型只能在 `loom::model` 里使用，这个 cfg 只给 `cargo xtask loom` 编译。

#[cfg(kxed_loom)]
pub(crate) use loom::sync::atomic;
#[cfg(not(kxed_loom))]
pub(crate) use std::sync::atomic;

#[cfg(not(kxed_loom))]
pub(crate) type Mutex<T> = std::sync::Mutex<T>;
#[cfg(not(kxed_loom))]
pub(crate) type MutexGuard<'a, T> = std::sync::MutexGuard<'a, T>;

/// loom 的 `lock()` 返回 `Result`，guard 没有中毒语义，这里包成直接返回 guard 的形态。
#[cfg(kxed_loom)]
pub(crate) struct Mutex<T>(loom::sync::Mutex<T>);

#[cfg(kxed_loom)]
impl<T> Mutex<T> {
    pub(crate) fn new(value: T) -> Self {
        Self(loom::sync::Mutex::new(value))
    }
}

#[cfg(kxed_loom)]
impl<T: Default> Default for Mutex<T> {
    fn default() -> Self {
        Self(loom::sync::Mutex::new(T::default()))
    }
}

#[cfg(kxed_loom)]
pub(crate) type MutexGuard<'a, T> = loom::sync::MutexGuard<'a, T>;

/// 两种实现的取锁形态不同：std 返回 `Result`，loom 直接返回 guard。中毒只可能来自临界区里的 panic，被守护的临界区没有可 panic 的步骤，这里统一按取到锁处理。
#[cfg(kxed_loom)]
pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.0.lock().unwrap()
}

#[cfg(not(kxed_loom))]
pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}
