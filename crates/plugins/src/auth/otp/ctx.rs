use crate::auth::otp::OtpService;
use kxed_core::{AppCtx, AppErr};
use std::sync::Arc;

/// 从任意持有 [`AppCtx`] 的上下文获取 [`OtpService`]；未安装 [`OtpPlugin`](crate::auth::otp::OtpPlugin) 时返回 500 `state_not_registered`。
pub trait AppCtxOtp {
    /// 返回应用注册的 [`OtpService`] 服务句柄。
    fn otp(&self) -> Result<Arc<OtpService>, AppErr>;
}

impl<C: AsRef<AppCtx> + ?Sized> AppCtxOtp for C {
    #[track_caller]
    fn otp(&self) -> Result<Arc<OtpService>, AppErr> {
        self.as_ref().require_state::<OtpService>()
    }
}
