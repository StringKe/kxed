//! runtime 调用组件代码的唯一 panic 边界：panic 穿出会中止宿主的命令任务，
//! 已摘出 page 表或已登记的 page 就没人清理。panic payload 可能带业务数据，只记阶段。

use crate::LiveComponent;
use futures_util::FutureExt;
use std::future::Future;
use std::panic::{catch_unwind, AssertUnwindSafe};

#[derive(Debug)]
pub(super) struct Panicked;

/// 只截 poll 期间的 panic：组件方法在返回 future 前同步执行的代码也会 panic，要放进 async 块再传入。
pub(super) async fn guarded<F: Future>(future: F) -> Result<F::Output, Panicked> {
    AssertUnwindSafe(future)
        .catch_unwind()
        .await
        .map_err(|_| Panicked)
}

pub(super) fn guarded_sync<T>(call: impl FnOnce() -> T) -> Result<T, Panicked> {
    catch_unwind(AssertUnwindSafe(call)).map_err(|_| Panicked)
}

/// drop 的 panic 按释放失败返回，调用方的摘除与计账照常做完。
pub(super) async fn drop_component(component: &mut dyn LiveComponent) -> crate::LiveResult {
    guarded(async { component.drop_component().await })
        .await
        .unwrap_or_else(|Panicked| {
            Err(crate::LiveError::internal("component panicked during drop"))
        })
}
