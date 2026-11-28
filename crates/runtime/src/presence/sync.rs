//! 自写同步结构的原语入口：`cfg(kxed_loom)` 下换成 loom 的实现，模型才能穷举线程交错。
//! loom 的类型只能在 `loom::model` 里使用，这个 cfg 只给 `cargo xtask loom` 编译。

#[cfg(kxed_loom)]
pub(crate) use loom::sync::atomic;
#[cfg(not(kxed_loom))]
pub(crate) use std::sync::atomic;

#[cfg(not(kxed_loom))]
pub(crate) use parking_lot::{Mutex, MutexGuard};

/// loom 的 `lock()` 返回 `Result`，guard 没有中毒语义，这里包成与 `parking_lot` 同形的 API。
#[cfg(kxed_loom)]
pub(crate) struct Mutex<T>(loom::sync::Mutex<T>);

#[cfg(kxed_loom)]
impl<T> Mutex<T> {
    pub(crate) fn new(value: T) -> Self {
        Self(loom::sync::Mutex::new(value))
    }

    pub(crate) fn lock(&self) -> MutexGuard<'_, T> {
        self.0.lock().unwrap()
    }
}

#[cfg(kxed_loom)]
pub(crate) type MutexGuard<'a, T> = loom::sync::MutexGuard<'a, T>;
