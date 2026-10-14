use crate::{AuthSessions, PasswordVerifier, TwoFactorLogin};
use kxed_core::crypto::AppCtxCrypto;
use kxed_core::{AppCtx, AppErr};
use kxed_plugin_security::RateLimiter;
use std::sync::Arc;

/// 从任何带 `AppCtx` 的上下文取认证服务；没有安装 `AuthPlugin` 时返回 500、code `state_missing`。
pub trait AppCtxAuth {
    /// 缺省 guard 的登录、签发与撤销。
    fn auth_sessions(&self) -> Result<Arc<AuthSessions>, AppErr>;

    /// 按 `auth.password.*` 参数生成与校验密码哈希。
    fn passwords(&self) -> Result<Arc<PasswordVerifier>, AppErr>;

    /// 缺省 guard 的两步登录；challenge 用 `app.key` 签名，未配置时 500 `app_key_missing`。
    /// 第二步失败计数用 `SecurityPlugin` 发布的 `RateLimiter`，没装时用 `AuthPlugin` 发布的本 App 进程内计数。
    fn two_factor_login(&self) -> Result<TwoFactorLogin, AppErr>;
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

    #[track_caller]
    fn two_factor_login(&self) -> Result<TwoFactorLogin, AppErr> {
        let sessions = self.auth_sessions()?;
        let limiter = match self.as_ref().state::<RateLimiter>() {
            Some(shared) => (*shared).clone(),
            None => self
                .as_ref()
                .require_state::<ProcessSecondFactors>()?
                .0
                .clone(),
        };
        Ok(TwoFactorLogin::new(
            self.as_ref().signer()?,
            sessions.guard(),
            limiter,
        ))
    }
}

/// 没注册 `SecurityPlugin` 时 `AuthPlugin` 在 start 发布的第二步失败计数；集群里由 `rate_limit` 面把关。
pub(crate) struct ProcessSecondFactors(pub(crate) RateLimiter);
