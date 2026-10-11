use crate::{Resident, ResidentId, ResidentRef, ResidentService};
use kxed_core::command::CommandProcess;
use kxed_core::AppCtx;

/// 从任何带 `AppCtx` 的上下文取 Resident 句柄，取句柄本身不会失败：
/// id 非法在调用时返回 `InvalidId`（400），没有安装 `ResidentPlugin` 或已经 drain 时返回 `Closed`。
/// 运维命令的进程不承载 Resident 也不在集群里，句柄上的调用同样返回 `Closed`。
pub trait AppCtxResidents {
    fn resident<R: Resident>(&self, id: impl Into<String>) -> ResidentRef<R>;
}

impl<C: AsRef<AppCtx> + ?Sized> AppCtxResidents for C {
    fn resident<R: Resident>(&self, id: impl Into<String>) -> ResidentRef<R> {
        let ctx = self.as_ref();
        // 命令进程里没有可达的宿主：不交出 service，调用立即结束，不等 `residents.call_retry` 的预算耗尽。
        let service = if CommandProcess::active(&ctx.app_state()) {
            None
        } else {
            ctx.state::<ResidentService>()
        };
        ResidentRef::new(service, ResidentId::new(id.into()))
    }
}
