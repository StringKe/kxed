use crate::{AuthSessions, PasswordVerifier, TwoFactorLogin};
use kxed_core::crypto::AppCtxCrypto;
use kxed_core::{AppCtx, AppErr};
use kxed_plugin_security::RateLimiter;
use std::sync::{Arc, LazyLock};

/// 从任何带 `AppCtx` 的上下文取认证服务；没有安装 `AuthPlugin` 时返回 500、code `state_missing`。
pub trait AppCtxAuth {
    /// 缺省 guard 的登录、签发与撤销。
    fn auth_sessions(&self) -> Result<Arc<AuthSessions>, AppErr>;

    /// 按 `auth.password.*` 参数生成与校验密码哈希。
    fn passwords(&self) -> Result<Arc<PasswordVerifier>, AppErr>;

    /// 缺省 guard 的两步登录；challenge 用 `app.key` 签名，未配置时 500 `app_key_missing`。
    /// 第二步失败计数用 `SecurityPlugin` 发布的 `RateLimiter`，没装时按进程计数。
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
        let limiter = self
            .as_ref()
            .state::<RateLimiter>()
            .map_or_else(|| PROCESS_LIMITER.clone(), |shared| (*shared).clone());
        Ok(TwoFactorLogin::new(
            self.as_ref().signer()?,
            sessions.guard(),
            limiter,
        ))
    }
}

/// 没装 `SecurityPlugin` 时第二步的失败按进程计数；多进程部署装它，计数随 HTTP 限流一起进 Redis。
static PROCESS_LIMITER: LazyLock<RateLimiter> = LazyLock::new(RateLimiter::process_local);
