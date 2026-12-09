//! 内置公开 procedure：`auth.login` 与 `auth.login_two_factor`，仅在显式调用 `AuthPlugin::with_accounts()` 或注册 `AccountApiPlugin` 时对外暴露，与 HTTP `/login` 共享同一套 `accounts` 与 `auth_sessions` 服务。

use crate::auth::{AppCtxAuth, AuthPrincipal, LoginOptions, LoginStep};
use kxed_core::utoipa::{self, ToSchema};
use kxed_core::{AppCtx, AppErr, ExposeSecret, SecretString};
use kxed_runtime::procedure::mutation;
use serde::{Deserialize, Serialize};
use std::fmt;

#[derive(Serialize, Deserialize, garde::Validate, ToSchema)]
pub struct Credentials {
    #[garde(length(chars, min = 1, max = 256))]
    pub username: String,
    #[garde(length(chars, min = 1, max = 1024))]
    pub password: String,
}

impl fmt::Debug for Credentials {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Credentials")
            .field("username", &self.username)
            .field("password", &"[REDACTED]")
            .finish()
    }
}

#[derive(Serialize, Deserialize, garde::Validate, ToSchema)]
pub struct TwoFactorCode {
    #[garde(length(chars, min = 1, max = 512))]
    pub challenge: String,
    #[garde(length(chars, min = 1, max = 32))]
    pub code: String,
}

impl fmt::Debug for TwoFactorCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TwoFactorCode")
            .field("challenge", &"[REDACTED]")
            .field("code", &"[REDACTED]")
            .finish()
    }
}

#[derive(Serialize, Deserialize, ToSchema)]
pub struct LoginResponse {
    pub token: Option<String>,
    pub two_factor: Option<String>,
}

impl fmt::Debug for LoginResponse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LoginResponse")
            .field("token", &self.token.as_ref().map(|_| "[REDACTED]"))
            .field("two_factor", &self.two_factor.as_ref().map(|_| "[REDACTED]"))
            .finish()
    }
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

#[cfg(test)]
mod tests {
    use super::{Credentials, LoginResponse, TwoFactorCode};

    #[test]
    fn debug_redacts_credentials_and_tokens() {
        let creds = Credentials {
            username: "alice".to_owned(),
            password: "super-secret-password".to_owned(),
        };
        let rendered = format!("{creds:?}");
        assert!(rendered.contains("alice"), "{rendered}");
        assert!(!rendered.contains("super-secret-password"), "{rendered}");
        assert!(rendered.contains("[REDACTED]"), "{rendered}");

        let tfa = TwoFactorCode {
            challenge: "challenge-secret".to_owned(),
            code: "123456".to_owned(),
        };
        let tfa_rendered = format!("{tfa:?}");
        assert!(!tfa_rendered.contains("challenge-secret"), "{tfa_rendered}");
        assert!(!tfa_rendered.contains("123456"), "{tfa_rendered}");

        let resp = LoginResponse {
            token: Some("bearer-token-secret".to_owned()),
            two_factor: Some("two-factor-secret".to_owned()),
        };
        let resp_rendered = format!("{resp:?}");
        assert!(!resp_rendered.contains("bearer-token-secret"), "{resp_rendered}");
        assert!(!resp_rendered.contains("two-factor-secret"), "{resp_rendered}");
    }
}
