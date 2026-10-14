use crate::{AuthSessions, PasswordVerifier};
use kxed_core::{AppCtx, AppErr};
use std::sync::Arc;

/// 从任何带 `AppCtx` 的上下文取认证服务；没有安装 `AuthPlugin` 时返回 500、code `state_missing`。
pub trait AppCtxAuth {
    /// 缺省 guard 的登录、签发与撤销。
    fn auth_sessions(&self) -> Result<Arc<AuthSessions>, AppErr>;

    /// 按 `auth.password.*` 参数生成与校验密码哈希。
    fn passwords(&self) -> Result<Arc<PasswordVerifier>, AppErr>;
}

impl<C: AsRef<AppCtx> + ?Sized> AppCtxAuth for C {
    #[track_caller]
    fn auth_sessions(&self) -> Result<Arc<AuthSessions>, AppErr> {
        self.as_ref().require_state::<AuthSessions>()
    }

    #[track_caller]
    fn passwords(&self) -> Result<Arc<PasswordVerifier>, AppErr> {
        self.as_ref().require_state::<PasswordVerifier>()
    }
}
