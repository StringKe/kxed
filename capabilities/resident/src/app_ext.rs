use crate::{Resident, ResidentError, ResidentId, ResidentRef, ResidentService};
use kxed_core::AppCtx;

/// 从任何带 `AppCtx` 的上下文取 Resident 句柄。service 取自 `AppState`，没有安装 `ResidentPlugin` 或已经 drain 时返回
/// [`ResidentError::Closed`]；拿到的句柄之后的调用仍由 service 自身判定是否关闭。
pub trait AppCtxResidents {
    fn resident<R: Resident>(&self, id: ResidentId) -> Result<ResidentRef<R>, ResidentError>;
}

impl<C: AsRef<AppCtx> + ?Sized> AppCtxResidents for C {
    fn resident<R: Resident>(&self, id: ResidentId) -> Result<ResidentRef<R>, ResidentError> {
        let service = self
            .as_ref()
            .state::<ResidentService>()
            .ok_or(ResidentError::Closed)?;
        if service.is_closed() {
            return Err(ResidentError::Closed);
        }
        Ok(service.of::<R>(id))
    }
}
