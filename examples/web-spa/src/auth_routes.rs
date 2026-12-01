use crate::board::SessionInfo;
use kxed::plugins::auth::{AppCtxAuth, AuthPrincipal, LoginOptions};
use kxed::plugins::session::Session;
use kxed::prelude::*;

#[derive(Debug, Deserialize)]
pub struct LoginRequest {
    username: String,
}

pub async fn login(
    session: Session,
    ctx: AppCtx,
    Json(body): Json<LoginRequest>,
) -> Result<Json<SessionInfo>, AppErr> {
    let username = body.username.trim();
    if username.is_empty() || username.chars().count() > 32 {
        return Err(AppErr::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "username must be 1..=32 characters",
        )
        .with_code("invalid_username"));
    }
    ctx.auth_sessions()?
        .login(
            &session,
            AuthPrincipal::new(username),
            LoginOptions::default(),
        )
        .await?;
    Ok(Json(SessionInfo {
        authenticated: true,
        username: Some(username.to_owned()),
    }))
}

pub async fn logout(session: Session, ctx: AppCtx) -> Result<Json<SessionInfo>, AppErr> {
    ctx.auth_sessions()?.logout(&session).await?;
    Ok(Json(SessionInfo {
        authenticated: false,
        username: None,
    }))
}
