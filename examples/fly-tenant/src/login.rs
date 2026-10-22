//! 给 SPA 与移动端的 JSON 登录：`FlyTwoFactor` 做密码一步与 TOTP 一步，验过签发 bearer token。两条路由没有登录者，
//! 登记在 `config/auth.toml` 的 `anonymous_paths`；失败计数与网页登录共用账户库里的同一份。

use kxed::config::SecretString;
use kxed::plugins::auth::{AuthPrincipal, LoginOptions, LoginStep};
use kxed::plugins::livecell::FlyTwoFactor;
use kxed::prelude::*;
use kxed::serde_json::{json, Value};

pub const ROUTE: &str = "/api/login";
pub const TWO_FACTOR_ROUTE: &str = "/api/login/two-factor";

#[derive(Deserialize)]
pub struct Login {
    pub username: String,
    pub password: SecretString,
    /// 要进入的租户；token 的角色按它判定，签发时核对成员资格。
    pub tenant: Option<String>,
}

#[derive(Deserialize)]
pub struct TwoFactor {
    pub challenge: String,
    pub code: String,
}

/// 没启用 TOTP 的账户直接得到 `{"token": ".."}`，启用了的得到 `{"two_factor": "<challenge>"}`；
/// 凭据不符 401 `invalid_credentials`，不是所选租户的成员时签发被拒，也是 401；限流 429 `rate_limited`。
pub async fn login(ctx: AppCtx, Json(login): Json<Login>) -> Result<Json<Value>, AppErr> {
    let accounts = ctx.fly_two_factor()?;
    let tenant = login.tenant.as_deref();
    match accounts
        .login(&login.username, login.password, tenant)
        .await?
    {
        LoginStep::Authenticated(principal) => issue(&accounts, principal).await,
        LoginStep::Challenge(challenge) => Ok(Json(json!({ "two_factor": challenge }))),
    }
}

/// challenge 加 TOTP 码或恢复码换 `{"token": ".."}`；码不符 401 `invalid_two_factor`，challenge 失效 401 `invalid_login_challenge`。
pub async fn two_factor(ctx: AppCtx, Json(step): Json<TwoFactor>) -> Result<Json<Value>, AppErr> {
    let accounts = ctx.fly_two_factor()?;
    let principal = accounts.verify(&step.challenge, &step.code).await?;
    issue(&accounts, principal).await
}

async fn issue(accounts: &FlyTwoFactor, principal: AuthPrincipal) -> Result<Json<Value>, AppErr> {
    let sessions = accounts.auth_sessions();
    let issued = sessions
        .issue_token(principal, LoginOptions::default())
        .await?;
    Ok(Json(json!({ "token": issued.token.expose_secret() })))
}
