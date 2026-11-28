//! 自写同步结构的同步原语入口：`cfg(kxed_loom)` 下换成 loom 的实现，模型才能穷举线程交错。
//! loom 的类型只能在 `loom::model` 里使用，这个 cfg 只给 `cargo xtask loom` 编译。

#[cfg(all(kxed_loom, test))]
pub(crate) use loom::sync::atomic;
#[cfg(not(all(kxed_loom, test)))]
pub(crate) use std::sync::atomic;
