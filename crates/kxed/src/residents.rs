//! Resident 便利面：`ResidentCtxExt::jobs()` 把 Resident handler 接到与 Task handler 相同的 `JobCtx` 出站面；
//! `resident::<R>(id)` 是 `ResidentRef::new` 的小写自由函数形式，与 `#[resident]` 属性宏共享同一标识符
//! （macro 与 value 命名空间不冲突）。

use crate::{JobCtx, Resident, ResidentCtx, ResidentError, ResidentId, ResidentRef};

/// `ResidentCtx` 的 facade 便利扩展。`state<T>()` 已经是 `ResidentCtx` 的
/// crate 级 inherent 方法，Rust 方法解析里同名 inherent 方法总是优先于
/// trait 方法，这里不重复声明一个会被静默遮蔽、永远调不到的 `state<T>()`。
pub trait ResidentCtxExt {
    /// 与 Task handler 共用的出站面；`JobCtx::current()` 读取的是进程级
    /// `ACTIVE_RUNTIME`，Resident actor 与 Task worker 运行在同一个进程
    /// runtime 上，不需要额外接线就能在 handler 里直接调用。
    fn jobs(&self) -> JobCtx;
}

impl ResidentCtxExt for ResidentCtx {
    fn jobs(&self) -> JobCtx {
        JobCtx::current()
    }
}

/// 从进程内已安装的 `ACTIVE` `ResidentService` 构造一个指向 `id` 的
/// [`ResidentRef`]；没有任何 `#[resident]` 声明、或 service 尚未 `start`
/// 时返回 [`ResidentError::Closed`]。
pub fn resident<R: Resident>(id: ResidentId) -> Result<ResidentRef<R>, ResidentError> {
    ResidentRef::new(id)
}
