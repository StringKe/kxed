use crate::StackConfig;
use kxed::prelude::*;
use kxed_plugins::auth::jsonwebtoken::{encode, Algorithm, EncodingKey, Header};
use kxed_plugins::auth::AuthConfig;
use kxed_plugins::cache::AppCtxCache;
use kxed_plugins::seaorm::AppCtxDatabase;
use kxed_plugins::session::{AppCtxSession, Session, SessionStoreLocality};

#[derive(Serialize)]
pub(crate) struct BackendInfo {
    name: String,
    environment: String,
    session_store: &'static str,
}

#[derive(Serialize)]
pub(crate) struct TokenResponse {
    access_token: String,
    token_type: &'static str,
    expires_in: u64,
}

#[derive(Serialize)]
struct Claims<'a> {
    sub: &'a str,
    tenant: &'a str,
    role: &'a str,
    iss: &'a str,
    aud: &'a str,
    exp: u64,
}

#[derive(Serialize)]
pub(crate) struct VisitCount {
    visits: u64,
}

#[derive(Deserialize)]
pub(crate) struct CacheInput {
    value: String,
}

#[derive(Serialize)]
pub(crate) struct CacheOutput {
    key: String,
    value: String,
}

#[derive(Serialize)]
pub(crate) struct Profile {
    subject: String,
    tenant: String,
    scheme: String,
}

pub(crate) async fn index(ctx: AppCtx) -> Result<Json<BackendInfo>, AppErr> {
    let app = ctx.config::<StackConfig>()?;
    let session_store = ctx.session_scope()?;
    Ok(Json(BackendInfo {
        name: app.name.clone(),
        environment: ctx.environment()?,
        session_store: match session_store.locality() {
            SessionStoreLocality::ProcessLocal => "process_local",
            SessionStoreLocality::Shared => "shared",
            SessionStoreLocality::CallerDefined => "caller_defined",
        },
    }))
}

pub(crate) async fn issue_token(ctx: AppCtx) -> Result<Json<TokenResponse>, AppErr> {
    let app = ctx.config::<StackConfig>()?;
    if !app.demo_token_issuer {
        return Err(AppErr::new(StatusCode::NOT_FOUND, "route not found"));
    }
    let auth = ctx.config::<AuthConfig>()?;
    let secret = auth
        .jwt
        .secret
        .as_ref()
        .ok_or_else(|| AppErr::internal("example token issuer requires auth.jwt.secret"))?;
    let issuer = auth
        .jwt
        .issuers
        .first()
        .ok_or_else(|| AppErr::internal("JWT issuer unavailable"))?;
    let audience = auth
        .jwt
        .audiences
        .first()
        .ok_or_else(|| AppErr::internal("JWT audience unavailable"))?;
    let header = Header::new(Algorithm::HS256);
    let expires_in = 600;
    let claims = Claims {
        sub: "1001",
        tenant: "example",
        role: "admin",
        iss: issuer,
        aud: audience,
        exp: kxed_plugins::auth::jsonwebtoken::get_current_timestamp() + expires_in,
    };
    let encoding = EncodingKey::from_base64_secret(secret.expose_secret())
        .map_err(|error| AppErr::internal(format_args!("JWT signing key is invalid: {error}")))?;
    let access_token = encode(&header, &claims, &encoding)
        .map_err(|error| AppErr::internal(format_args!("JWT signing failed: {error}")))?;
    Ok(Json(TokenResponse {
        access_token,
        token_type: "Bearer",
        expires_in,
    }))
}

pub(crate) async fn session_visits(session: Session) -> Result<Json<VisitCount>, AppErr> {
    let visits = session
        .get::<u64>("visits")
        .await?
        .unwrap_or_default()
        .saturating_add(1);
    session.insert("visits", visits).await?;
    Ok(Json(VisitCount { visits }))
}

pub(crate) async fn cache_put(
    Path(key): Path<String>,
    ctx: AppCtx,
    Json(input): Json<CacheInput>,
) -> Result<Json<CacheOutput>, AppErr> {
    let cache = ctx.cache()?;
    cache.insert(key.as_str(), input.value.as_bytes()).await?;
    Ok(Json(CacheOutput {
        key,
        value: input.value,
    }))
}

pub(crate) async fn cache_get(
    Path(key): Path<String>,
    ctx: AppCtx,
) -> Result<Json<CacheOutput>, AppErr> {
    let cache = ctx.cache()?;
    let value = cache.get(&key).await?.ok_or_else(AppErr::not_found)?;
    Ok(Json(CacheOutput {
        key,
        value: String::from_utf8_lossy(&value).into_owned(),
    }))
}

/// `reporting` 是 `database.connections.reporting` 的具名连接，external 环境指向报表只读库。
pub(crate) async fn database_health(ctx: AppCtx) -> Result<&'static str, AppErr> {
    ctx.db()?.ping().await?;
    ctx.db_of("reporting")?.ping().await?;
    Ok("database ready\nreporting ready\n")
}

pub(crate) async fn admin_overview(ctx: AppCtx) -> Result<&'static str, AppErr> {
    let identity = ctx.require_identity().await?;
    if identity.metadata("role") != Some("admin") {
        return Err(AppErr::forbidden());
    }
    Ok("admin\n")
}

pub(crate) async fn private_profile(ctx: AppCtx) -> Result<Json<Profile>, AppErr> {
    let identity = ctx.require_identity().await?;
    Ok(Json(Profile {
        subject: identity.subject().to_owned(),
        tenant: identity.tenant().unwrap_or_default().to_owned(),
        scheme: identity.scheme().to_owned(),
    }))
}
