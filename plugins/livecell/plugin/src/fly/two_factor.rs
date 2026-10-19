//! Fly 账户表接 JSON 两步登录：`FlyTwoFactor::login` 做密码一步，`FlyTwoFactor::verify` 做第二步，
//! 应用不必为 `fly_users` 自己实现 `TwoFactorAccounts`，也不必另写 `AccountError` 到 `AppErr` 的映射。

use super::account_error_of;
use kxed_core::{AppCtx, AppErr, GuardName, StatusCode};
use kxed_livecell_fly::account::{AccountError, AccountLogin, AccountPrincipal, AccountService};
use kxed_livecell_fly::seaorm::SeaOrmAccountService;
use kxed_plugin_auth::{
    AppCtxAuth, AuthError, AuthPrincipal, AuthSessions, StoredTotp, TotpSecret, TwoFactorAccounts,
    TwoFactorLogin, UnavailableCause,
};
use std::sync::Arc;
use std::time::Duration;

/// `FlyAccountPlugin::seaorm` 在 start 时发布，handler 用 `ctx.fly_two_factor()?` 取；它与 `FlyAccounts` 共用同一份
/// `SeaOrmAccountService`，密码运算只有一个名额池。签发与两步登录都按账户所属 guard 取，不必另传 guard：
/// ```
/// use kxed_core::{AppCtx, AppErr, ExposeSecret};
/// use kxed_plugin_auth::LoginOptions;
/// use kxed_plugin_livecell::{AppCtxLivecell, FlyLoginStep};
///
/// /// `POST /api/login`，body 带用户名、密码与要进入的租户；失败是 401、429 或 503 的 `AppErr`。
/// async fn login(ctx: &AppCtx, username: &str, password: &str, tenant: &str) -> Result<serde_json::Value, AppErr> {
///     let accounts = ctx.fly_two_factor()?;
///     match accounts.login(ctx, username, password, Some(tenant)).await? {
///         FlyLoginStep::Authenticated(principal) => {
///             let issued = accounts.auth_sessions(ctx)?.issue_token(principal, LoginOptions::default()).await?;
///             Ok(serde_json::json!({ "token": issued.token.expose_secret() }))
///         }
///         FlyLoginStep::Challenge(challenge) => Ok(serde_json::json!({ "two_factor": challenge })),
///     }
/// }
///
/// /// `POST /api/login/two-factor`，body 是 `{"challenge": "..", "code": ".."}`；租户随 challenge 带回。
/// async fn two_factor(ctx: &AppCtx, challenge: &str, code: &str) -> Result<String, AppErr> {
///     let accounts = ctx.fly_two_factor()?;
///     let principal = accounts.verify(ctx, challenge, code).await?;
///     let issued = accounts.auth_sessions(ctx)?.issue_token(principal, LoginOptions::default()).await?;
///     Ok(issued.token.expose_secret().to_owned())
/// }
/// ```
pub struct FlyTwoFactor {
    service: Arc<SeaOrmAccountService>,
    guard: GuardName,
}

/// [`FlyTwoFactor::login`] 的结论；两支的 principal 都带账户当前的安全戳，改密码、停用都会撤销签出的 token。
#[derive(Debug)]
pub enum FlyLoginStep {
    /// 没启用 TOTP 的账户，交给 `auth_sessions(ctx)?.issue_token` 签发；不是所带租户的成员时签发返回 401。
    Authenticated(AuthPrincipal),
    /// 启用了 TOTP 的账户：challenge 交给客户端，第二步连同验证码交给 [`FlyTwoFactor::verify`]。
    Challenge(String),
}

impl FlyTwoFactor {
    /// 自己构造 service 的应用把交给 `FlyAccounts::new` 的同一个 `Arc` 传进来，两个入口才共用一个密码运算名额池；
    /// `guard` 与 `FlyAccounts::with_guard` 一致，没写时传 `auth.default_guard`，名字不合规则时返回说明。
    pub fn new(service: Arc<SeaOrmAccountService>, guard: impl AsRef<str>) -> Result<Self, String> {
        let guard = GuardName::new(guard.as_ref()).map_err(|error| error.to_string())?;
        Ok(Self { service, guard })
    }

    /// 账户表的其余读写；密码一步用 [`FlyTwoFactor::login`]，限流与网页登录共用同一组库内计数。
    pub fn service(&self) -> &SeaOrmAccountService {
        &self.service
    }

    /// 账户所属的 guard，[`FlyTwoFactor::auth_sessions`] 与 [`FlyTwoFactor::two_factor_login`] 都按它取。
    pub fn guard(&self) -> &GuardName {
        &self.guard
    }

    /// 密码一步：来源取 `ctx.client_ip()`，`tenant` 写进 principal，challenge 签名时带着它、第二步原样带回。
    /// 凭据不符 401 `invalid_credentials`，限流 429 `rate_limited` 带 30 秒 `Retry-After`，存储或密码运算名额不可用 503。
    pub async fn login(
        &self,
        ctx: &impl AsRef<AppCtx>,
        username: &str,
        password: &str,
        tenant: Option<&str>,
    ) -> Result<FlyLoginStep, AppErr> {
        let source = ctx.as_ref().client_ip();
        let login = self.service.login(username, password, source).await;
        match login.map_err(login_failure)? {
            AccountLogin::Authenticated(account) => {
                Ok(FlyLoginStep::Authenticated(principal(account, tenant)))
            }
            AccountLogin::Challenge(account) => {
                let login = self.two_factor_login(ctx)?;
                Ok(FlyLoginStep::Challenge(
                    login.challenge(&principal(account, tenant))?,
                ))
            }
        }
    }

    /// 第二步：读写网页登录用的安全戳、TOTP 密钥、step 与恢复码，验过才交出要签发的 principal；错误同 `PendingLogin::verify`。
    pub async fn verify(
        &self,
        ctx: &impl AsRef<AppCtx>,
        challenge: &str,
        code: &str,
    ) -> Result<AuthPrincipal, AppErr> {
        let pending = self.two_factor_login(ctx)?.open(challenge)?;
        pending.verify(self, code).await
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

fn principal(account: AccountPrincipal, tenant: Option<&str>) -> AuthPrincipal {
    let principal = AuthPrincipal::new(account.subject).with_security_stamp(account.security_stamp);
    match tenant {
        Some(tenant) => principal.with_tenant(tenant),
        None => principal,
    }
}

/// 与账户页的 429 用同一个下限；实际窗口由 `AccountService` 决定。
const RATE_LIMITED_RETRY_AFTER: Duration = Duration::from_secs(30);

/// 管理面把 `InvalidCredentials` 记作 422，登录接口要 401（与 auth `with_accounts()` 同一个 code），所以这里另有一张表。
fn login_failure(error: AccountError) -> AppErr {
    match error {
        AccountError::InvalidCredentials => {
            AppErr::new(StatusCode::UNAUTHORIZED, error.to_string())
                .with_code("invalid_credentials")
        }
        AccountError::RateLimited => AppErr::new(StatusCode::TOO_MANY_REQUESTS, error.to_string())
            .with_code("rate_limited")
            .with_retry_after(RATE_LIMITED_RETRY_AFTER),
        AccountError::Unavailable => {
            AppErr::new(StatusCode::SERVICE_UNAVAILABLE, error.to_string())
        }
        other => account_error_of(other),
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

        let unavailable = login_failure(AccountError::Unavailable).into_response();
        assert_eq!(unavailable.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(unavailable.headers().get(RETRY_AFTER).unwrap(), "1");

        let missing = login_failure(AccountError::NotMember);
        assert_eq!(missing.status(), StatusCode::NOT_FOUND);
    }
}
