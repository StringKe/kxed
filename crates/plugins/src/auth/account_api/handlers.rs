use crate::auth::{AppCtxAuth, AuthPrincipal, LoginOptions, LoginStep, TotpEnrollment};
use axum::extract::State;
use kxed_core::{AppCtx, AppErr, ExposeSecret, Json, SecretString, StatusCode};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

#[derive(Deserialize)]
pub(super) struct Credentials {
    username: String,
    password: SecretString,
}

#[derive(Deserialize)]
pub(super) struct TwoFactor {
    challenge: String,
    code: String,
}

#[derive(Deserialize)]
pub(super) struct Password {
    password: SecretString,
}

#[derive(Deserialize)]
pub(super) struct Confirm {
    setup: String,
    code: String,
}

#[derive(Serialize)]
pub(super) struct Token {
    token: String,
}

#[derive(Serialize)]
#[serde(untagged)]
pub(super) enum LoginResponse {
    Token(Token),
    TwoFactor { two_factor: String },
}

#[derive(Serialize)]
pub(super) struct Confirmation {
    confirmation: String,
}

#[derive(Serialize)]
pub(super) struct RecoveryCodes {
    recovery_codes: Vec<String>,
}

async fn token(ctx: &AppCtx, principal: AuthPrincipal) -> Result<Token, AppErr> {
    let issued = ctx
        .auth_sessions()?
        .issue_token(principal, LoginOptions::default())
        .await?;
    Ok(Token {
        token: issued.token.expose_secret().to_owned(),
    })
}

pub(super) async fn register(
    ctx: AppCtx,
    Json(form): Json<Credentials>,
) -> Result<Json<Token>, AppErr> {
    let principal = ctx
        .accounts()?
        .register(&form.username, form.password)
        .await?;
    Ok(Json(token(&ctx, principal).await?))
}

pub(super) async fn login(
    ctx: AppCtx,
    Json(form): Json<Credentials>,
) -> Result<Json<LoginResponse>, AppErr> {
    let step = ctx.accounts()?.login(&form.username, form.password).await?;
    Ok(Json(match step {
        LoginStep::Authenticated(principal) => LoginResponse::Token(token(&ctx, principal).await?),
        LoginStep::Challenge(challenge) => LoginResponse::TwoFactor {
            two_factor: challenge,
        },
    }))
}

pub(super) async fn two_factor(
    ctx: AppCtx,
    Json(form): Json<TwoFactor>,
) -> Result<Json<Token>, AppErr> {
    let principal = ctx.accounts()?.verify(&form.challenge, &form.code).await?;
    Ok(Json(token(&ctx, principal).await?))
}

pub(super) async fn logout(ctx: AppCtx) -> Result<StatusCode, AppErr> {
    let identity = ctx.require_identity().await?;
    ctx.auth_sessions()?.revoke_current(&identity).await?;
    Ok(StatusCode::NO_CONTENT)
}

pub(super) async fn confirm_password(
    ctx: AppCtx,
    Json(form): Json<Password>,
) -> Result<Json<Confirmation>, AppErr> {
    let identity = ctx.require_identity().await?;
    let confirmation = ctx
        .accounts()?
        .confirm_password(&identity, form.password)
        .await?;
    Ok(Json(Confirmation { confirmation }))
}

pub(super) async fn begin_totp(
    State(issuer): State<Arc<str>>,
    ctx: AppCtx,
) -> Result<Json<TotpEnrollment>, AppErr> {
    let identity = ctx.require_identity().await?;
    let accounts = ctx.accounts()?;
    let user = accounts.current(&identity).await?;
    let enrollment = accounts
        .totp_setup()
        .begin(&identity, &issuer, &user.username)
        .await?;
    Ok(Json(enrollment))
}

pub(super) async fn confirm_totp(
    ctx: AppCtx,
    Json(form): Json<Confirm>,
) -> Result<Json<RecoveryCodes>, AppErr> {
    let identity = ctx.require_identity().await?;
    let recovery_codes = ctx
        .accounts()?
        .totp_setup()
        .confirm(&identity, &form.setup, &form.code)
        .await?;
    Ok(Json(RecoveryCodes { recovery_codes }))
}
