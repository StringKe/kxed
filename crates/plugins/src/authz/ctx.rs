use crate::authz::AuthorizationService;
use kxed_core::{AppCtx, AppErr};
use std::sync::Arc;

/// 从任意持有 [`AppCtx`] 的上下文获取 [`AuthorizationService`]；未注册 [`AuthorizationPlugin`](crate::authz::AuthorizationPlugin) 时返回 500 `state_not_registered`。
pub trait AppCtxAuthorization {
    /// 返回应用注册的 [`AuthorizationService`] 句柄。
    fn authorization(&self) -> Result<Arc<AuthorizationService>, AppErr>;
}

impl<C: AsRef<AppCtx> + ?Sized> AppCtxAuthorization for C {
    #[track_caller]
    fn authorization(&self) -> Result<Arc<AuthorizationService>, AppErr> {
        self.as_ref().require_state::<AuthorizationService>()
    }
}
