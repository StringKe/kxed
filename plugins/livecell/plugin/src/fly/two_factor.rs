//! Fly 账户表接 JSON 两步登录：`FlyTwoFactor::two_factor_login(ctx)?` 的 `verify` 直接收 `FlyTwoFactor`，
//! 应用不必为 `fly_users` 自己实现 `TwoFactorAccounts`。

use kxed_core::{AppCtx, AppErr, GuardName};
use kxed_livecell_fly::account::AccountError;
use kxed_livecell_fly::seaorm::SeaOrmAccountService;
use kxed_plugin_auth::{
    AppCtxAuth, AuthError, AuthSessions, StoredTotp, TotpSecret, TwoFactorAccounts, TwoFactorLogin,
    UnavailableCause,
};
use std::sync::Arc;

/// `FlyAccountPlugin::seaorm` 在 start 时发布，handler 用 `ctx.fly_two_factor()?` 取；自己构造 service 的应用用 [`FlyTwoFactor::new`] 包一份同库的
/// `SeaOrmAccountService` 并写明账户所属 guard。签发与两步登录经 [`FlyTwoFactor::auth_sessions`] 与 [`FlyTwoFactor::two_factor_login`] 按账户所属 guard 取，不必另传 guard；
/// 密码一步按 `AccountLogin` 两支签发 token 或给出 challenge，租户经 `with_tenant` 进 token，签发时核对成员资格：
/// ```
/// use kxed_core::{AppCtx, AppErr, ExposeSecret};
/// use kxed_livecell_fly::account::{AccountLogin, AccountPrincipal, AccountService};
/// use kxed_plugin_auth::{AuthPrincipal, LoginOptions};
/// use kxed_plugin_livecell::{login_error_of, AppCtxLivecell};
///
/// /// 带上账户当前的安全戳，改密码、停用都会撤销这个 token；不是该租户成员时签发返回 401。
/// fn signed(account: AccountPrincipal, tenant: &str) -> AuthPrincipal {
///     AuthPrincipal::new(account.subject)
///         .with_security_stamp(account.security_stamp)
///         .with_tenant(tenant)
/// }
///
/// /// `POST /api/login`，body 带用户名、密码与要进入的租户；失败经 `login_error_of` 回 401、429 或 503。
/// async fn login(ctx: &AppCtx, username: &str, password: &str, tenant: &str) -> Result<serde_json::Value, AppErr> {
///     let accounts = ctx.fly_two_factor()?;
///     let result = accounts.service().login(username, password, ctx.client_ip()).await;
///     match result.map_err(login_error_of)? {
///         AccountLogin::Authenticated(account) => {
///             let issued = accounts.auth_sessions(ctx)?.issue_token(signed(account, tenant), LoginOptions::default()).await?;
///             Ok(serde_json::json!({ "token": issued.token.expose_secret() }))
///         }
///         AccountLogin::Challenge(account) => {
///             let challenge = accounts.two_factor_login(ctx)?.challenge(&signed(account, tenant))?;
///             Ok(serde_json::json!({ "two_factor": challenge }))
///         }
///     }
/// }
///
/// /// `POST /api/login/two-factor`，body 是 `{"challenge": "..", "code": ".."}`；租户随 challenge 带回。
/// async fn two_factor(ctx: &AppCtx, challenge: &str, code: &str) -> Result<String, AppErr> {
///     let accounts = ctx.fly_two_factor()?;
///     let principal = accounts.two_factor_login(ctx)?.open(challenge)?.verify(&accounts, code).await?;
///     let issued = accounts.auth_sessions(ctx)?.issue_token(principal, LoginOptions::default()).await?;
///     Ok(issued.token.expose_secret().to_owned())
/// }
/// ```
pub struct FlyTwoFactor {
    service: SeaOrmAccountService,
    guard: GuardName,
}

impl FlyTwoFactor {
    /// `guard` 是这批账户所属的 guard，与 `FlyAccounts::with_guard` 一致，省略时是 `auth.default_guard`。
    pub fn new(service: SeaOrmAccountService, guard: GuardName) -> Self {
        Self { service, guard }
    }

    /// 密码那一步用它的 `AccountService::login`，限流与网页登录共用同一组库内计数。
    pub fn service(&self) -> &SeaOrmAccountService {
        &self.service
    }

    /// 账户所属的 guard，[`FlyTwoFactor::auth_sessions`] 与 [`FlyTwoFactor::two_factor_login`] 都按它取。
    pub fn guard(&self) -> &GuardName {
        &self.guard
    }

    /// 账户所属 guard 的签发与撤销，即 `ctx.auth_sessions_of(self.guard())`；错误同它。
    #[track_caller]
    pub fn auth_sessions(&self, ctx: &impl AsRef<AppCtx>) -> Result<Arc<AuthSessions>, AppErr> {
        ctx.auth_sessions_of(&self.guard)
    }

    /// 账户所属 guard 的两步登录，即 `ctx.two_factor_login_of(self.guard())`；challenge 用途与失败计数落在这个 guard 名下。
    #[track_caller]
    pub fn two_factor_login(&self, ctx: &impl AsRef<AppCtx>) -> Result<TwoFactorLogin, AppErr> {
        ctx.two_factor_login_of(&self.guard)
    }
}

impl TwoFactorAccounts for FlyTwoFactor {
    async fn security_stamp(&self, subject: &str) -> Result<Option<String>, AuthError> {
        self.service
            .security_stamp(subject)
            .await
            .map_err(store_error)
    }

    async fn totp(&self, subject: &str) -> Result<Option<StoredTotp>, AuthError> {
        let enrolled = self.service.enrolled_totp(subject).await;
        let Some(enrolled) = enrolled.map_err(store_error)? else {
            return Ok(None);
        };
        let secret = TotpSecret::from_bytes(&enrolled.secret).map_err(|error| {
            AuthError::unavailable_detailed(UnavailableCause::StoreCorrupt, error)
        })?;
        Ok(Some(StoredTotp {
            secret,
            last_step: Some(enrolled.last_step),
        }))
    }

    async fn advance_totp(&self, subject: &str, step: i64) -> Result<bool, AuthError> {
        self.service
            .advance_totp_step(subject, step)
            .await
            .map_err(store_error)
    }

    async fn consume_recovery_code(&self, subject: &str, code: &str) -> Result<bool, AuthError> {
        self.service
            .consume_recovery_code(subject, code)
            .await
            .map_err(store_error)
    }
}

/// 这几个读写只会因库故障或 TOTP 密钥解不开失败，两者都按存储不可用 503。
fn store_error(error: AccountError) -> AuthError {
    AuthError::unavailable_detailed(UnavailableCause::StoreQuery, error)
}
