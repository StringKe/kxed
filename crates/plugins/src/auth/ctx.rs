#[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
use crate::auth::accounts::AccountTable;
#[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
use crate::auth::SeaOrmAccounts;
use crate::auth::{
    AuthGuards, AuthRateLimiter, AuthSessions, PasswordVerifier, PersonalAccessTokens, RecentAuth,
    TotpAccounts, TotpSetup, TwoFactorLogin,
};
use crate::security::RateLimiter;
use kxed_core::crypto::AppCtxCrypto;
use kxed_core::{AppCtx, AppErr, GuardName};
use std::sync::Arc;

/// 在任意持有 `AppCtx` 的上下文中获取认证服务的扩展 trait；未注册 `AuthPlugin` 时返回 500 `state_not_registered`。
pub trait AppCtxAuth {
    /// 获取配置的默认守卫名称（`auth.default_guard`），供任务、定时作业与命令在仅有账户标识时构造 `Uid` 或收件人。
    fn default_guard(&self) -> Result<GuardName, AppErr>;

    /// 获取默认守卫的有状态会话与令牌管理器。
    fn auth_sessions(&self) -> Result<Arc<AuthSessions>, AppErr>;

    /// 获取具名 `guard` 的有状态会话与令牌管理器；守卫未声明或未绑定认证存储时返回 500 `auth_store_not_registered`。
    fn auth_sessions_of(&self, guard: impl AsRef<str>) -> Result<Arc<AuthSessions>, AppErr>;

    /// 获取具名 `guard` 的 Personal Access Token 管理句柄；未声明或未绑定存储时返回 500 `auth_store_not_registered`。
    fn pat(&self, guard: impl AsRef<str>) -> Result<PersonalAccessTokens, AppErr>;

    /// 获取按 `auth.password.*` 配置运行的 Argon2id 密码哈希生成与校验服务。
    fn password_verifier(&self) -> Result<Arc<PasswordVerifier>, AppErr>;

    /// 获取默认守卫的两步登录挑战与校验入口；挑战由 `app.key` 签名（未配置返回 500 `app_key_missing`），限流优先使用 `SecurityPlugin` 发布的限流器。
    fn two_factor_login(&self) -> Result<TwoFactorLogin, AppErr>;

    /// 获取具名 `guard` 的两步登录入口，按该守卫隔离挑战用途与失败配额；守卫未绑定认证存储时返回 500 `auth_store_not_registered`。
    fn two_factor_login_of(&self, guard: impl AsRef<str>) -> Result<TwoFactorLogin, AppErr>;

    /// 为自定义账户存储获取默认守卫的 TOTP 自助绑定管理入口；使用内置账户表时请改为调用 `ctx.accounts()?.totp_setup()`。
    fn totp_setup<A: TotpAccounts>(&self, accounts: A) -> Result<TotpSetup<A>, AppErr>;

    /// 为自定义账户存储获取具名 `guard` 的 TOTP 自助绑定管理入口，仅接受归属该守卫的身份。
    fn totp_setup_of<A: TotpAccounts>(
        &self,
        guard: impl AsRef<str>,
        accounts: A,
    ) -> Result<TotpSetup<A>, AppErr>;

    /// 获取敏感操作近期重认证服务；确认令牌由 `app.key` 签名（未配置返回 500 `app_key_missing`）。
    fn recent_auth(&self) -> Result<RecentAuth, AppErr>;

    /// 获取身份无关的三维防撞库认证限流器；注册 `SecurityPlugin` 时自动复用其限流后端，仅注册 `AuthPlugin` 时使用进程内限流器。
    fn auth_rate_limiter(&self) -> Result<AuthRateLimiter, AppErr>;

    /// 获取 `AuthPlugin::with_accounts()` 注册的内置 SeaORM 账户表服务并绑定当前请求的 `ClientIp`；未启用内置账户表时返回 500 `state_not_registered`。
    #[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
    #[cfg_attr(
        docsrs,
        doc(cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm"))))
    )]
    fn accounts(&self) -> Result<SeaOrmAccounts, AppErr>;
}

impl<C: AsRef<AppCtx> + ?Sized> AppCtxAuth for C {
    #[track_caller]
    fn default_guard(&self) -> Result<GuardName, AppErr> {
        let guards = self.as_ref().require_state::<AuthGuards>()?;
        Ok(guards.default_guard().clone())
    }

    #[track_caller]
    fn auth_sessions(&self) -> Result<Arc<AuthSessions>, AppErr> {
        self.as_ref().require_state::<AuthSessions>()
    }

    #[track_caller]
    fn auth_sessions_of(&self, guard: impl AsRef<str>) -> Result<Arc<AuthSessions>, AppErr> {
        let guard = guard.as_ref();
        let guards = self.as_ref().require_state::<AuthGuards>()?;
        if let Some(sessions) = guards.get(guard) {
            return Ok(sessions.clone());
        }
        let reason = if guards.is_declared(guard) {
            "has no AuthStore"
        } else {
            "is not declared"
        };
        Err(AppErr::wiring(format!(
            "authentication guard {guard} {reason}; declare it with AuthGuard::with_store or AuthGuard::with_database"
        ))
        .with_code("auth_store_not_registered"))
    }

    #[track_caller]
    fn pat(&self, guard: impl AsRef<str>) -> Result<PersonalAccessTokens, AppErr> {
        Ok(PersonalAccessTokens::new(self.auth_sessions_of(guard)?))
    }

    #[track_caller]
    fn password_verifier(&self) -> Result<Arc<PasswordVerifier>, AppErr> {
        self.as_ref().require_state::<PasswordVerifier>()
    }

    #[track_caller]
    fn two_factor_login(&self) -> Result<TwoFactorLogin, AppErr> {
        two_factor_login_on(self.as_ref(), &*self.auth_sessions()?)
    }

    #[track_caller]
    fn two_factor_login_of(&self, guard: impl AsRef<str>) -> Result<TwoFactorLogin, AppErr> {
        two_factor_login_on(self.as_ref(), &*self.auth_sessions_of(guard)?)
    }

    #[track_caller]
    fn totp_setup<A: TotpAccounts>(&self, accounts: A) -> Result<TotpSetup<A>, AppErr> {
        totp_setup_on(self.as_ref(), &*self.auth_sessions()?, accounts)
    }

    #[track_caller]
    fn totp_setup_of<A: TotpAccounts>(
        &self,
        guard: impl AsRef<str>,
        accounts: A,
    ) -> Result<TotpSetup<A>, AppErr> {
        totp_setup_on(self.as_ref(), &*self.auth_sessions_of(guard)?, accounts)
    }

    #[track_caller]
    fn recent_auth(&self) -> Result<RecentAuth, AppErr> {
        let ctx = self.as_ref();
        let signer = ctx.signer()?;
        let limiter = limiter(ctx)?;
        Ok(match ctx.state::<PasswordVerifier>() {
            Some(passwords) => RecentAuth::new(signer, limiter, passwords),
            None => RecentAuth::without_password(signer, limiter),
        })
    }

    #[track_caller]
    fn auth_rate_limiter(&self) -> Result<AuthRateLimiter, AppErr> {
        Ok(AuthRateLimiter::new(limiter(self.as_ref())?))
    }

    #[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
    #[track_caller]
    fn accounts(&self) -> Result<SeaOrmAccounts, AppErr> {
        let ctx = self.as_ref();
        let table = ctx.state::<AccountTable>().ok_or_else(|| {
            AppErr::wiring(
                "the account table is not published; register AuthPlugin::new().with_accounts()",
            )
            .with_code("state_not_registered")
        })?;
        Ok(SeaOrmAccounts::new(
            table,
            self.password_verifier()?,
            limiter(ctx)?,
            self.auth_sessions()?,
            ctx.signer()?,
        )
        .with_source(ctx.client_ip()))
    }
}

#[track_caller]
fn two_factor_login_on(ctx: &AppCtx, sessions: &AuthSessions) -> Result<TwoFactorLogin, AppErr> {
    Ok(
        TwoFactorLogin::bound(ctx.signer()?, sessions.guard(), limiter(ctx)?)
            .observed(&sessions.events),
    )
}

#[track_caller]
fn totp_setup_on<A: TotpAccounts>(
    ctx: &AppCtx,
    sessions: &AuthSessions,
    accounts: A,
) -> Result<TotpSetup<A>, AppErr> {
    Ok(TotpSetup::bound(
        ctx.signer()?,
        sessions.guard(),
        limiter(ctx)?,
        accounts,
    ))
}

#[track_caller]
fn limiter(ctx: &AppCtx) -> Result<RateLimiter, AppErr> {
    match ctx.state::<RateLimiter>() {
        Some(shared) => Ok((*shared).clone()),
        None => Ok(ctx.require_state::<ProcessTwoFactor>()?.0.clone()),
    }
}

/// 没注册 `SecurityPlugin` 时 `AuthPlugin` 在 start 发布的登录、两步验证与确认密码失败计数；集群里由 `rate_limit` 面把关。
pub(crate) struct ProcessTwoFactor(pub(crate) RateLimiter);
