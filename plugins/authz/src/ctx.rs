use crate::AuthorizationService;
use kxed_core::{AppCtx, AppErr};
use std::sync::Arc;

/// 从任何带 `AppCtx` 的上下文取 [`AuthorizationService`]；没有安装 `AuthorizationPlugin` 时返回 500、code `state_not_registered`。
pub trait AppCtxAuthorization {
    fn authorization(&self) -> Result<Arc<AuthorizationService>, AppErr>;
}

impl<C: AsRef<AppCtx> + ?Sized> AppCtxAuthorization for C {
    #[track_caller]
    fn authorization(&self) -> Result<Arc<AuthorizationService>, AppErr> {
        self.as_ref().require_state::<AuthorizationService>()
    }
}
