//! Fly 账户表接 JSON 两步登录：`ctx.two_factor_login()?` 的 `verify` 直接收 `FlySecondFactors`，
//! 应用不必为 `fly_users` 自己实现 `SecondFactorAccounts`。

use kxed_core::AppErr;
use kxed_livecell_fly::account::AccountError;
use kxed_livecell_fly::seaorm::SeaOrmAccountService;
use kxed_plugin_auth::{AuthError, SecondFactorAccounts, StoredTotp, TotpSecret, UnavailableCause};
use kxed_plugin_seaorm::sea_orm::DatabaseTransaction;

/// `FlyAccountPlugin::seaorm` 在 start 时发布到 AppState；自己构造 service 的应用用 [`FlySecondFactors::new`] 包一份同库的
/// `SeaOrmAccountService`。密码一步按 `AccountLogin` 两支签发 token 或给出 challenge，租户经 `with_tenant` 进 token，签发时核对成员资格：
/// ```
/// use kxed_core::{AppCtx, AppErr, ExposeSecret, StatusCode};
/// use kxed_livecell_fly::account::{AccountError, AccountLogin, AccountPrincipal, AccountService};
/// use kxed_plugin_auth::{AppCtxAuth, AuthPrincipal, LoginOptions};
/// use kxed_plugin_livecell::FlySecondFactors;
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
///     let factors = ctx.require_state::<FlySecondFactors>()?;
///     let result = factors.service().login(username, password, ctx.client_ip()).await;
///     match result.map_err(refused)? {
///         AccountLogin::Authenticated(account) => {
///             let issued = ctx.auth_sessions()?.issue_token(signed(account, tenant), LoginOptions::default()).await?;
///             Ok(serde_json::json!({ "token": issued.token.expose_secret() }))
///         }
///         AccountLogin::Challenge(challenge) => {
///             let challenge = ctx.two_factor_login()?.challenge(&signed(challenge.principal, tenant))?;
///             Ok(serde_json::json!({ "two_factor": challenge }))
///         }
///     }
/// }
///
/// /// `POST /api/login/two-factor`，body 是 `{"challenge": "..", "code": ".."}`；租户随 challenge 带回。
/// async fn two_factor(ctx: &AppCtx, challenge: &str, code: &str) -> Result<String, AppErr> {
///     let factors = ctx.require_state::<FlySecondFactors>()?;
///     let principal = ctx.two_factor_login()?.open(challenge)?.verify(&*factors, code).await?;
///     let issued = ctx.auth_sessions()?.issue_token(principal, LoginOptions::default()).await?;
///     Ok(issued.token.expose_secret().to_owned())
/// }
/// ```
pub struct FlySecondFactors(SeaOrmAccountService);

impl FlySecondFactors {
    pub fn new(service: SeaOrmAccountService) -> Self {
        Self(service)
    }

    /// 密码那一步用它的 `AccountService::login`，限流与网页登录共用同一组库内计数。
    pub fn service(&self) -> &SeaOrmAccountService {
        &self.0
    }

    /// 在应用自己的事务里删账户，与业务行的删除一起提交或回滚，错误与 [`crate::FlyAdmin`] 同一组状态码与 code。
    pub async fn delete_user_within(
        &self,
        txn: &DatabaseTransaction,
        user: i64,
    ) -> Result<(), AppErr> {
        self.0
            .delete_user_within(txn, user)
            .await
            .map_err(super::account_error_of)
    }
}

impl SecondFactorAccounts for FlySecondFactors {
    async fn security_stamp(&self, subject: &str) -> Result<Option<String>, AuthError> {
        self.0.security_stamp(subject).await.map_err(store_error)
    }

    async fn totp(&self, subject: &str) -> Result<Option<StoredTotp>, AuthError> {
        let Some(enrolled) = self.0.enrolled_totp(subject).await.map_err(store_error)? else {
            return Ok(None);
        };
        let secret = TotpSecret::from_bytes(&enrolled.secret)
            .map_err(|error| AuthError::unavailable_by(UnavailableCause::StoreCorrupt, error))?;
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
    AuthError::unavailable_by(UnavailableCause::StoreQuery, error)
}
