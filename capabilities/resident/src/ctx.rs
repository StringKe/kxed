use crate::{Resident, ResidentId, ResidentRef, ResidentService};
use kxed_core::{AppCtx, AppErr, StatusCode};
use std::sync::Arc;

/// 从任何带 `AppCtx` 的上下文取 Resident 句柄，取句柄本身不会失败：
/// id 非法在调用时返回 `InvalidId`（400），没有安装 `ResidentPlugin` 或已经 drain 时返回 `Closed`。
/// 运维命令的进程不承载 Resident 也不在集群里，句柄上的调用同样返回 `Closed`。
pub trait AppCtxResidents {
    fn resident<R: Resident>(&self, id: impl Into<String>) -> ResidentRef<R>;

    /// 放置观察与 `is_owned_locally` 要用的 [`ResidentService`]；没有任何 `#[resident]` 声明时 500 `state_not_registered`，
    /// 运维命令的进程里 503 `resident_closed`。
    fn residents(&self) -> Result<Arc<ResidentService>, AppErr>;
}

impl<C: AsRef<AppCtx> + ?Sized> AppCtxResidents for C {
    fn resident<R: Resident>(&self, id: impl Into<String>) -> ResidentRef<R> {
        // 命令进程里没有可达的宿主：不交出 service，调用立即结束，不等 `residents.call_retry` 的预算耗尽。
        // 是不是命令进程由 service 在构造时记下，这里不再查一次 `AppState`。
        let service = self
            .as_ref()
            .state::<ResidentService>()
            .filter(|service| !service.is_in_command_process());
        ResidentRef::new(service, ResidentId::new(id.into()))
    }

    #[track_caller]
    fn residents(&self) -> Result<Arc<ResidentService>, AppErr> {
        let service = self.as_ref().require_state::<ResidentService>()?;
        if service.is_in_command_process() {
            return Err(AppErr::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "a command process does not host residents",
            )
            .with_code("resident_closed"));
        }
        Ok(service)
    }
}
