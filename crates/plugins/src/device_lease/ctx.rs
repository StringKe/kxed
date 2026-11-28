use crate::device_lease::DeviceLease;
use kxed_core::{AppCtx, AppErr};
use std::sync::Arc;

/// 从任意持有 [`AppCtx`] 的上下文获取 [`DeviceLease`]；未安装 [`DeviceLeasePlugin`](crate::device_lease::DeviceLeasePlugin) 时返回 500 `state_not_registered`。
pub trait AppCtxDeviceLease {
    /// 返回应用注册的 [`DeviceLease`] 服务句柄。
    fn device_lease(&self) -> Result<Arc<DeviceLease>, AppErr>;
}

impl<C: AsRef<AppCtx> + ?Sized> AppCtxDeviceLease for C {
    #[track_caller]
    fn device_lease(&self) -> Result<Arc<DeviceLease>, AppErr> {
        self.as_ref().require_state::<DeviceLease>()
    }
}
