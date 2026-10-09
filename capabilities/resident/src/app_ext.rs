use crate::{Resident, ResidentId, ResidentRef, ResidentService};
use kxed_core::AppCtx;

/// 从任何带 `AppCtx` 的上下文取 Resident 句柄，取句柄本身不会失败：
/// id 非法在调用时返回 `InvalidId`（400），没有安装 `ResidentPlugin` 或已经 drain 时返回 `Closed`。
pub trait AppCtxResidents {
    fn resident<R: Resident>(&self, id: impl Into<String>) -> ResidentRef<R>;
}

impl<C: AsRef<AppCtx> + ?Sized> AppCtxResidents for C {
    fn resident<R: Resident>(&self, id: impl Into<String>) -> ResidentRef<R> {
        ResidentRef::new(
            self.as_ref().state::<ResidentService>(),
            ResidentId::new(id.into()),
        )
    }
}
