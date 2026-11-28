//! 自写同步结构的同步原语入口：`cfg(kxed_loom)` 的测试构建换成 loom 的实现，模型才能穷举线程交错。
//! loom 是 dev-dependency，只有本 crate 的 test target 能用，作为依赖编译时仍用 std。

#[cfg(all(kxed_loom, test))]
pub(crate) use loom::sync::atomic;
#[cfg(not(all(kxed_loom, test)))]
pub(crate) use std::sync::atomic;

#[cfg(all(kxed_loom, test))]
pub(crate) use loom::sync::{Arc, Mutex, MutexGuard, RwLock};
#[cfg(not(all(kxed_loom, test)))]
pub(crate) use std::sync::{Arc, Mutex, MutexGuard, RwLock};
