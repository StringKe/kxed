//! 内置公开 procedure：`auth.login` 与 `auth.login_two_factor`，仅在显式调用 `AuthPlugin::with_accounts()` 或注册 `AccountApiPlugin` 时对外暴露，与 HTTP `/login` 共享同一套 `accounts` 与 `auth_sessions` 服务。

use crate::auth::{AppCtxAuth, AuthPrincipal, LoginOptions, LoginStep};
use kxed_core::utoipa::{self, ToSchema};
use kxed_core::{AppCtx, AppErr, ExposeSecret, SecretString};
use kxed_runtime::procedure::mutation;
use serde::{Deserialize, Serialize};

#[derive(Debug, Serialize, Deserialize, garde::Validate, ToSchema)]
pub struct Credentials {
    #[garde(length(chars, min = 1, max = 256))]
    pub username: String,
    #[garde(length(chars, min = 1, max = 1024))]
    pub password: String,
}

#[derive(Debug, Serialize, Deserialize, garde::Validate, ToSchema)]
pub struct TwoFactorCode {
    #[garde(length(chars, min = 1, max = 512))]
    pub challenge: String,
    #[garde(length(chars, min = 1, max = 32))]
    pub code: String,
}

#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct LoginResponse {
    pub token: Option<String>,
    pub two_factor: Option<String>,
}

#[mutation(name = "auth.login", public)]
async fn login(ctx: &AppCtx, input: Credentials) -> Result<LoginResponse, AppErr> {
    let step = ctx
        .accounts()?
        .login(&input.username, SecretString::from(input.password))
        .await?;
    Ok(match step {
        LoginStep::Authenticated(principal) => LoginResponse {
            token: Some(issue(ctx, principal).await?),
            two_factor: None,
        },
        LoginStep::Challenge(challenge) => LoginResponse {
            token: None,
            two_factor: Some(challenge),
        },
    })
}

#[mutation(name = "auth.login_two_factor", public)]
async fn login_two_factor(ctx: &AppCtx, input: TwoFactorCode) -> Result<LoginResponse, AppErr> {
    let principal = ctx
        .accounts()?
        .verify(&input.challenge, &input.code)
        .await?;
    Ok(LoginResponse {
        token: Some(issue(ctx, principal).await?),
        two_factor: None,
    })
}

async fn issue(ctx: &AppCtx, principal: AuthPrincipal) -> Result<String, AppErr> {
    let issued = ctx
        .auth_sessions()?
        .issue_token(principal, LoginOptions::default())
        .await?;
    Ok(issued.token.expose_secret().to_owned())
}
