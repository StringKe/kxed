//! Fly 账户表接 JSON 两步登录：`FlyTwoFactor::login` 做密码一步，`FlyTwoFactor::verify` 做第二步，
//! 应用不必为 `fly_users` 自己实现 `TwoFactorAccounts`，也不必另写 `AccountError` 到 `AppErr` 的映射。

use super::account_error::{account_error_of, DENIED_CODE, UNAVAILABLE_CODE};
use super::admin::SERVICE_MISMATCH_CODE;
use super::FlyAccounts;
use crate::AppCtxLivecell;
use kxed_core::{AppCtx, AppErr, ExposeSecret, GuardName, SecretString, StatusCode};
use kxed_livecell_fly::account::{AccountError, AccountLogin, AccountPrincipal};
use kxed_livecell_fly::seaorm::SeaOrmAccountService;
use kxed_plugin_auth::{
    AppCtxAuth, AuthError, AuthPrincipal, AuthSessions, LoginStep, StoredTotp, TotpSecret,
    TwoFactorAccounts, TwoFactorLogin, UnavailableCause,
};
use std::sync::Arc;

/// `ctx.fly_two_factor()?` 每次取一份，绑定这个请求的来源与 Fly 账户所属的 guard；账户 service 就是 `FlyAccounts` 那一份，
/// 网页登录与 JSON 登录共用一个密码运算名额池。方法与 auth `ctx.accounts()?` 的 `login`、`verify`、`auth_sessions` 同名同形：
/// ```
/// use kxed_core::{AppCtx, AppErr, ExposeSecret, SecretString};
/// use kxed_plugin_auth::{LoginOptions, LoginStep};
/// use kxed_plugin_livecell::AppCtxLivecell;
///
/// /// `POST /api/login`，body 带用户名、密码与要进入的租户；失败是 401、429 或 503 的 `AppErr`。
/// async fn login(ctx: &AppCtx, username: &str, password: SecretString, tenant: &str) -> Result<serde_json::Value, AppErr> {
///     let accounts = ctx.fly_two_factor()?;
///     match accounts.login(username, password, Some(tenant)).await? {
///         LoginStep::Authenticated(principal) => {
///             let issued = accounts.auth_sessions().issue_token(principal, LoginOptions::default()).await?;
///             Ok(serde_json::json!({ "token": issued.token.expose_secret() }))
///         }
///         LoginStep::Challenge(challenge) => Ok(serde_json::json!({ "two_factor": challenge })),
///     }
/// }
///
/// /// `POST /api/login/two-factor`，body 是 `{"challenge": "..", "code": ".."}`；租户随 challenge 带回。
/// async fn two_factor(ctx: &AppCtx, challenge: &str, code: &str) -> Result<String, AppErr> {
///     let accounts = ctx.fly_two_factor()?;
///     let principal = accounts.verify(challenge, code).await?;
///     let issued = accounts.auth_sessions().issue_token(principal, LoginOptions::default()).await?;
///     Ok(issued.token.expose_secret().to_owned())
/// }
/// ```
#[derive(Clone)]
pub struct FlyTwoFactor {
    ctx: AppCtx,
    accounts: Arc<FlyAccounts>,
    sessions: Arc<AuthSessions>,
}

impl FlyTwoFactor {
    /// 账户 service 不是 `SeaOrmAccountService` 时 500 `fly_account_service_mismatch`：TOTP 与恢复码只按它的表读写。
    pub(crate) fn bind(ctx: &AppCtx) -> Result<Self, AppErr> {
        let accounts = ctx.fly_accounts()?;
        let installed = accounts.installed().map_err(account_error_of)?;
        let two_factor = Self {
            ctx: ctx.clone(),
            sessions: installed.auth.clone(),
            accounts,
        };
        two_factor.service()?;
        Ok(two_factor)
    }

    /// `FlyAccounts` 用的那一份账户 service；限流、密码运算名额与网页登录共用。
    pub fn service(&self) -> Result<&SeaOrmAccountService, AppErr> {
        let service = self.accounts.service().map_err(account_error_of)?;
        service
            .admin_ref()
            .and_then(|admin| admin.downcast_ref::<SeaOrmAccountService>())
            .ok_or_else(|| {
                AppErr::wiring(
                    "FlyTwoFactor needs SeaOrmAccountService; the AccountService in use keeps its accounts elsewhere",
                )
                .with_code(SERVICE_MISMATCH_CODE)
            })
    }

    /// 账户所属的 guard：`FlyAccounts::with_guard` 写的那个，省略时为 `auth.default_guard`。
    pub fn guard(&self) -> &GuardName {
        self.sessions.guard()
    }

    /// 账户所属 guard 的签发与撤销，与 `ctx.auth_sessions_of(self.guard())?` 是同一个句柄。
    pub fn auth_sessions(&self) -> Arc<AuthSessions> {
        self.sessions.clone()
    }

    /// 密码一步：来源取 `ctx.client_ip()`，`tenant` 写进 principal，challenge 签名时带着它、第二步原样带回。
    /// `tenant` 是客户端自报的值，这里不核对成员资格：`auth_sessions()` 的 `issue_token` 或 cookie 登录的 `login` 签发时由 `FlyAccounts` 核对，非成员是 401；签发之前不要把 `principal.tenant` 当作可信租户。
    /// 凭据不符 401 `invalid_credentials`，限流 429 `rate_limited` 带 30 秒 `Retry-After`，存储或密码运算名额不可用 503 `fly_account_unavailable`。
    pub async fn login(
        &self,
        username: &str,
        password: SecretString,
        tenant: Option<&str>,
    ) -> Result<LoginStep, AppErr> {
        let service = self.accounts.service().map_err(account_error_of)?;
        let source = self.ctx.client_ip();
        let login = service
            .login(username, password.expose_secret(), source)
            .await;
        match login.map_err(login_failure)? {
            AccountLogin::Authenticated(account) => {
                Ok(LoginStep::Authenticated(principal(account, tenant)))
            }
            AccountLogin::Challenge(account) => {
                let challenge = self
                    .two_factor_login()?
                    .challenge(&principal(account, tenant))?;
                Ok(LoginStep::Challenge(challenge))
            }
        }
    }

    /// 第二步：读写网页登录用的安全戳、TOTP 密钥、step 与恢复码，验过才交出要签发的 principal；错误同 `PendingLogin::verify`。
    pub async fn verify(&self, challenge: &str, code: &str) -> Result<AuthPrincipal, AppErr> {
        let pending = self.two_factor_login()?.open(challenge)?;
        pending.verify(self, code).await
    }

    /// challenge 用途与失败计数落在账户所属的 guard 名下，与 `ctx.two_factor_login_of(self.guard())?` 相同。
    fn two_factor_login(&self) -> Result<TwoFactorLogin, AppErr> {
        self.ctx.two_factor_login_of(self.guard())
    }

    fn store(&self) -> Result<&SeaOrmAccountService, AuthError> {
        self.service()
            .map_err(|_| AuthError::unavailable(UnavailableCause::StoreQuery))
    }
}

fn principal(account: AccountPrincipal, tenant: Option<&str>) -> AuthPrincipal {
    let principal = AuthPrincipal::new(account.subject).with_security_stamp(account.security_stamp);
    match tenant {
        Some(tenant) => principal.with_tenant(tenant),
        None => principal,
    }
}

/// 管理面把 `InvalidCredentials` 记作 422，登录接口要 401（与 auth `with_accounts()` 同一个 code）；
/// 503 的文案不带给运维看的迁移提示，403 用登录页的「重新登录」文案，code 都与管理面相同。
fn login_failure(error: AccountError) -> AppErr {
    match error {
        AccountError::InvalidCredentials => {
            AppErr::new(StatusCode::UNAUTHORIZED, error.to_string())
                .with_code("invalid_credentials")
        }
        AccountError::Unavailable => {
            AppErr::new(StatusCode::SERVICE_UNAVAILABLE, error.to_string())
                .with_code(UNAVAILABLE_CODE)
        }
        AccountError::Denied => {
            AppErr::new(StatusCode::FORBIDDEN, error.to_string()).with_code(DENIED_CODE)
        }
        other => account_error_of(other),
    }
}

impl TwoFactorAccounts for FlyTwoFactor {
    async fn security_stamp(&self, subject: &str) -> Result<Option<String>, AuthError> {
        self.store()?
            .security_stamp(subject)
            .await
            .map_err(store_error)
    }

    async fn totp(&self, subject: &str) -> Result<Option<StoredTotp>, AuthError> {
        let enrolled = self.store()?.enrolled_totp(subject).await;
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
        self.store()?
            .advance_totp_step(subject, step)
            .await
            .map_err(store_error)
    }

    async fn consume_recovery_code(&self, subject: &str, code: &str) -> Result<bool, AuthError> {
        self.store()?
            .consume_recovery_code(subject, code)
            .await
            .map_err(store_error)
    }
}

/// 这几个读写只会因库故障或 TOTP 密钥解不开失败，两者都按存储不可用 503。
fn store_error(error: AccountError) -> AuthError {
    AuthError::unavailable_detailed(UnavailableCause::StoreQuery, error)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::header::RETRY_AFTER;
    use axum::response::IntoResponse;

    /// 客户端按状态码、code 与 `Retry-After` 分辨重输密码、稍后再试与服务暂不可用。
    #[test]
    fn login_failures_tell_the_client_what_to_do_next() {
        let refused = login_failure(AccountError::InvalidCredentials);
        assert_eq!(refused.status(), StatusCode::UNAUTHORIZED);
        assert_eq!(refused.code(), Some("invalid_credentials"));
        assert_eq!(refused.retry_after(), None);

        let limited = login_failure(AccountError::RateLimited);
        assert_eq!(limited.status(), StatusCode::TOO_MANY_REQUESTS);
        assert_eq!(limited.code(), Some("rate_limited"));
        let response = limited.into_response();
        assert_eq!(response.headers().get(RETRY_AFTER).unwrap(), "30");

        let unavailable = login_failure(AccountError::Unavailable);
        assert_eq!(unavailable.code(), Some(UNAVAILABLE_CODE));
        let unavailable = unavailable.into_response();
        assert_eq!(unavailable.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(unavailable.headers().get(RETRY_AFTER).unwrap(), "1");

        let missing = login_failure(AccountError::NotMember);
        assert_eq!(missing.status(), StatusCode::NOT_FOUND);

        let denied = login_failure(AccountError::Denied);
        assert_eq!(denied.code(), Some(DENIED_CODE));
        assert!(denied.to_string().contains("sign in again"), "{denied}");
    }
}
