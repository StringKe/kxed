//! Fly 账户表接 JSON 两步登录：`FlyTwoFactor::login` 做密码一步，`FlyTwoFactor::verify` 做第二步，
//! 第二步与网页挑战页共用账户行上的失败计数；应用不必另写 `AccountError` 到 `AppErr` 的映射。

use super::account_error::{account_error_of, DENIED_CODE, UNAVAILABLE_CODE};
use super::admin::SERVICE_MISMATCH_CODE;
use super::FlyAccounts;
use crate::AppCtxLivecell;
use kxed_core::{AppCtx, AppErr, ExposeSecret, GuardName, SecretString, StatusCode};
use kxed_livecell_fly::account::{AccountError, AccountLogin, AccountPrincipal};
use kxed_livecell_fly::seaorm::SeaOrmAccountService;
use kxed_plugin_auth::{AppCtxAuth, AuthPrincipal, AuthSessions, LoginStep, TwoFactorLogin};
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
    /// 账户 service 不是 `SeaOrmAccountService` 时 500 `fly_account_service_mismatch`。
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

    /// `FlyAccounts` 用的那一份账户 service；限流、两步验证的失败计数与密码运算名额与网页登录共用。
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

    /// 第二步：与网页挑战页走同一个 `AccountService::challenge`，失败计在账户行上同一份计数，两个入口合计每账户 300 秒 5 次，
    /// 验过清零。被改过、过期或账户已变的 challenge 401 `invalid_login_challenge`，码不符或重放 401 `invalid_two_factor`，满额 429 `rate_limited`。
    pub async fn verify(&self, challenge: &str, code: &str) -> Result<AuthPrincipal, AppErr> {
        let pending = self.two_factor_login()?.open(challenge)?;
        let Some(stamp) = pending.security_stamp() else {
            return Err(challenge_invalid());
        };
        let signed = AccountPrincipal {
            subject: pending.subject().to_owned(),
            security_stamp: stamp.to_owned(),
        };
        let service = self.accounts.service().map_err(account_error_of)?;
        let passed = service.challenge(&signed, code).await;
        let passed = passed.map_err(challenge_failure)?;
        if passed.subject != signed.subject {
            return Err(challenge_invalid());
        }
        Ok(principal(passed, pending.tenant()))
    }

    /// challenge 的签名用途落在账户所属的 guard 名下，与 `ctx.two_factor_login_of(self.guard())?` 相同。
    fn two_factor_login(&self) -> Result<TwoFactorLogin, AppErr> {
        self.ctx.two_factor_login_of(self.guard())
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

/// service 的 `Denied` 与 `NotFound` 是签发之后账户已变（改密、停用、删除、关闭 TOTP 都换安全戳），客户端回到密码那一步，code 与 auth 的 `PendingLogin::verify` 相同。
fn challenge_failure(error: AccountError) -> AppErr {
    match error {
        AccountError::InvalidCredentials => {
            AppErr::new(StatusCode::UNAUTHORIZED, "invalid two-factor code")
                .with_code("invalid_two_factor")
        }
        AccountError::Denied | AccountError::NotFound => challenge_invalid(),
        other => login_failure(other),
    }
}

fn challenge_invalid() -> AppErr {
    AppErr::new(
        StatusCode::UNAUTHORIZED,
        "login challenge is invalid or expired, or the account has changed; sign in again",
    )
    .with_code("invalid_login_challenge")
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

    /// 第二步码不符时重输，账户已变时回到密码那一步，满额时稍后再试。
    #[test]
    fn two_factor_failures_tell_a_wrong_code_from_a_changed_account() {
        let wrong = challenge_failure(AccountError::InvalidCredentials);
        assert_eq!(wrong.status(), StatusCode::UNAUTHORIZED);
        assert_eq!(wrong.code(), Some("invalid_two_factor"));
        for changed in [AccountError::Denied, AccountError::NotFound] {
            let voided = challenge_failure(changed);
            assert_eq!(voided.status(), StatusCode::UNAUTHORIZED);
            assert_eq!(voided.code(), Some("invalid_login_challenge"));
        }
        let limited = challenge_failure(AccountError::RateLimited);
        assert_eq!(limited.code(), Some("rate_limited"));
    }
}
