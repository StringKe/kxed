#[cfg(feature = "storage-sql")]
use crate::accounts::AccountTable;
#[cfg(feature = "storage-sql")]
use crate::SeaOrmAccounts;
use crate::{
    AuthGuards, AuthSessions, PasswordVerifier, RecentAuth, TotpAccounts, TotpSetup, TwoFactorLogin,
};
use kxed_core::crypto::AppCtxCrypto;
use kxed_core::{AppCtx, AppErr, GuardName};
use kxed_plugin_security::RateLimiter;
use std::sync::Arc;

/// 从任何带 `AppCtx` 的上下文取认证服务；没有安装 `AuthPlugin` 时返回 500、code `state_not_registered`。
pub trait AppCtxAuth {
    /// `auth.default_guard`。Task、Cron 与命令里只有账户 id 时用它拼 uid 或收件人，
    /// 例如 `Uid::of(&ctx.default_guard()?, id)`，不在代码里写死 guard 名。
    fn default_guard(&self) -> Result<GuardName, AppErr>;

    /// 缺省 guard 的登录、签发与撤销。
    fn auth_sessions(&self) -> Result<Arc<AuthSessions>, AppErr>;

    /// 名为 `guard` 的 guard 的登录、签发与撤销，非缺省 guard 的登录 POST 从这里取；`guard` 可传 `&str` 或 `&GuardName`。
    /// guard 未声明或没有认证记录存储时 500 `auth_store_not_registered`。
    fn auth_sessions_of(&self, guard: impl AsRef<str>) -> Result<Arc<AuthSessions>, AppErr>;

    /// 按 `auth.password.*` 参数生成与校验密码哈希。
    fn password_verifier(&self) -> Result<Arc<PasswordVerifier>, AppErr>;

    /// 缺省 guard 的两步登录；challenge 用 `app.key` 签名，未配置时 500 `app_key_missing`。
    /// 第二步失败计数用 `SecurityPlugin` 发布的 `RateLimiter`，没装时用 `AuthPlugin` 发布的本 App 进程内计数。
    fn two_factor_login(&self) -> Result<TwoFactorLogin, AppErr>;

    /// 名为 `guard` 的 guard 的两步登录，challenge 用途与失败计数都按这个 guard 区分；其余同 `two_factor_login`，
    /// guard 未声明或没有认证记录存储时与 `auth_sessions_of` 同一个 500 `auth_store_not_registered`。
    fn two_factor_login_of(&self, guard: impl AsRef<str>) -> Result<TwoFactorLogin, AppErr>;

    /// 应用自己的账户表上缺省 guard 的 TOTP 启用、确认、停用与恢复码重新生成；setup token 与失败计数同 `two_factor_login`。
    /// `with_accounts()` 的账户表不必另传，用 `ctx.accounts()?.totp_setup()`。
    fn totp_setup<A: TotpAccounts>(&self, accounts: A) -> Result<TotpSetup<A>, AppErr>;

    /// 名为 `guard` 的 guard 上的 TOTP 管理，只认这个 guard 的身份；错误同 `two_factor_login_of`。
    fn totp_setup_of<A: TotpAccounts>(
        &self,
        guard: impl AsRef<str>,
        accounts: A,
    ) -> Result<TotpSetup<A>, AppErr>;

    /// 重新校验密码后签发确认 token，用 `app.key` 签名，未配置时 500 `app_key_missing`；失败计数与 `two_factor_login` 用同一个限流器。
    fn recent_auth(&self) -> Result<RecentAuth, AppErr>;

    /// `AuthPlugin::new().with_accounts()` 的账户表，登录失败计数与 `two_factor_login` 用同一个限流器，来源取这个请求的 `ClientIp`；
    /// 没有用 `with_accounts()` 时 500 `state_not_registered`。
    #[cfg(feature = "storage-sql")]
    #[cfg_attr(docsrs, doc(cfg(feature = "storage-sql")))]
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
        Ok(RecentAuth::new(
            self.as_ref().signer()?,
            limiter(self.as_ref())?,
            self.password_verifier()?,
        ))
    }

    #[cfg(feature = "storage-sql")]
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
