use crate::resident::{Resident, ResidentId, ResidentRef, ResidentService};
use kxed_core::{AppCtx, AppErr, StatusCode};
use std::sync::Arc;

/// 为实现 `AsRef<AppCtx>` 的全部执行上下文提供 [`ResidentRef`] 与 [`ResidentService`] 访问入口。
/// 构造 [`ResidentRef`] 本身永不失败：非法 `id` 在调用时返回 `InvalidId`（400），未挂载插件、运行期已关闭或处于运维命令进程时返回 `Closed`（503）。
pub trait AppCtxResidents {
    /// 获取指向指定类型与业务 `id` 的实体引用句柄。
    fn resident<R: Resident>(&self, id: impl Into<String>) -> ResidentRef<R>;

    /// 获取进程内的 [`ResidentService`]；无 `#[resident]` 声明或未注册插件时返回 500 `state_not_registered`，运维命令进程中返回 503 `resident_closed`。
    fn residents(&self) -> Result<Arc<ResidentService>, AppErr>;
}

impl<C: AsRef<AppCtx> + ?Sized> AppCtxResidents for C {
    fn resident<R: Resident>(&self, id: impl Into<String>) -> ResidentRef<R> {
        // 命令进程不加入集群也不托管实体，直接置空 service 使调用立即以 `Closed` 返回。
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
