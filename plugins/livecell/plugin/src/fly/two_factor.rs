//! Fly 账户表接 JSON 两步登录：`ctx.two_factor_login()?` 的 `verify` 直接收 `FlyTwoFactor`，
//! 应用不必为 `fly_users` 自己实现 `TwoFactorAccounts`。

use kxed_livecell_fly::account::AccountError;
use kxed_livecell_fly::seaorm::SeaOrmAccountService;
use kxed_plugin_auth::{AuthError, StoredTotp, TotpSecret, TwoFactorAccounts, UnavailableCause};

/// `FlyAccountPlugin::seaorm` 在 start 时发布，handler 用 `ctx.fly_two_factor()?` 取；自己构造 service 的应用用 [`FlyTwoFactor::new`] 包一份同库的
/// `SeaOrmAccountService`。密码一步按 `AccountLogin` 两支签发 token 或给出 challenge，租户经 `with_tenant` 进 token，签发时核对成员资格：
/// ```
/// use kxed_core::{AppCtx, AppErr, ExposeSecret, StatusCode};
/// use kxed_livecell_fly::account::{AccountError, AccountLogin, AccountPrincipal, AccountService};
/// use kxed_plugin_auth::{AppCtxAuth, AuthPrincipal, LoginOptions};
/// use kxed_plugin_livecell::AppCtxLivecell;
///
/// /// 带上账户当前的安全戳，改密码、停用都会撤销这个 token；不是该租户成员时签发返回 401。
/// fn signed(account: AccountPrincipal, tenant: &str) -> AuthPrincipal {
///     AuthPrincipal::new(account.subject)
///         .with_security_stamp(account.security_stamp)
///         .with_tenant(tenant)
/// }
///
/// fn refused(error: AccountError) -> AppErr {
///     let status = match error {
///         AccountError::RateLimited => StatusCode::TOO_MANY_REQUESTS,
///         AccountError::Unavailable => StatusCode::SERVICE_UNAVAILABLE,
///         _ => StatusCode::UNAUTHORIZED,
///     };
///     AppErr::new(status, error.to_string())
/// }
///
/// /// `POST /api/login`，body 带用户名、密码与要进入的租户。
/// async fn login(ctx: &AppCtx, username: &str, password: &str, tenant: &str) -> Result<serde_json::Value, AppErr> {
///     let result = ctx.fly_two_factor()?.service().login(username, password, ctx.client_ip()).await;
///     match result.map_err(refused)? {
///         AccountLogin::Authenticated(account) => {
///             let issued = ctx.auth_sessions()?.issue_token(signed(account, tenant), LoginOptions::default()).await?;
///             Ok(serde_json::json!({ "token": issued.token.expose_secret() }))
///         }
///         AccountLogin::Challenge(account) => {
///             let challenge = ctx.two_factor_login()?.challenge(&signed(account, tenant))?;
///             Ok(serde_json::json!({ "two_factor": challenge }))
///         }
///     }
/// }
///
/// /// `POST /api/login/two-factor`，body 是 `{"challenge": "..", "code": ".."}`；租户随 challenge 带回。
/// async fn two_factor(ctx: &AppCtx, challenge: &str, code: &str) -> Result<String, AppErr> {
///     let accounts = ctx.fly_two_factor()?;
///     let principal = ctx.two_factor_login()?.open(challenge)?.verify(&*accounts, code).await?;
///     let issued = ctx.auth_sessions()?.issue_token(principal, LoginOptions::default()).await?;
///     Ok(issued.token.expose_secret().to_owned())
/// }
/// ```
pub struct FlyTwoFactor(SeaOrmAccountService);

impl FlyTwoFactor {
    pub fn new(service: SeaOrmAccountService) -> Self {
        Self(service)
    }

    /// 密码那一步用它的 `AccountService::login`，限流与网页登录共用同一组库内计数。
    pub fn service(&self) -> &SeaOrmAccountService {
        &self.0
    }
}

impl TwoFactorAccounts for FlyTwoFactor {
    async fn security_stamp(&self, subject: &str) -> Result<Option<String>, AuthError> {
        self.0.security_stamp(subject).await.map_err(store_error)
    }

    async fn totp(&self, subject: &str) -> Result<Option<StoredTotp>, AuthError> {
        let Some(enrolled) = self.0.enrolled_totp(subject).await.map_err(store_error)? else {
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
        self.0
            .advance_totp_step(subject, step)
            .await
            .map_err(store_error)
    }

    async fn consume_recovery_code(&self, subject: &str, code: &str) -> Result<bool, AuthError> {
        self.0
            .consume_recovery_code(subject, code)
            .await
            .map_err(store_error)
    }
}

/// 这几个读写只会因库故障或 TOTP 密钥解不开失败，两者都按存储不可用 503。
fn store_error(error: AccountError) -> AuthError {
    AuthError::unavailable_detailed(UnavailableCause::StoreQuery, error)
}
