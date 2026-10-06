use crate::{logged, AppConfig};
use kxed::axum::http::StatusCode;
use kxed::prelude::*;
use kxed::ConfigRepository;
use kxed_plugin_auth::jsonwebtoken::{encode, Algorithm, EncodingKey, Header};
use kxed_plugin_auth::{AuthConfig, JwtAlgorithm, JwtKeyMaterial};
use kxed_plugin_cache::{Cache, CacheError};
use kxed_plugin_seaorm::DatabaseConnection;
use kxed_plugin_session::{Session, SessionStoreLocality, SessionStoreScope};
use std::sync::Arc;

const INTERNAL: StatusCode = StatusCode::INTERNAL_SERVER_ERROR;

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
    let app = ctx
        .config::<AppConfig>()
        .map_err(|error| logged(INTERNAL, "application configuration unavailable", error))?;
    let repository = ctx
        .state::<ConfigRepository>()
        .ok_or_else(|| internal("configuration repository unavailable"))?;
    let session_store = ctx
        .state::<SessionStoreScope>()
        .ok_or_else(|| internal("session store unavailable"))?;
    Ok(Json(BackendInfo {
        name: app.name.clone(),
        environment: repository.environment().to_owned(),
        session_store: match session_store.locality() {
            SessionStoreLocality::ProcessLocal => "process_local",
            SessionStoreLocality::Shared => "shared",
            SessionStoreLocality::CallerDefined => "caller_defined",
        },
    }))
}

pub(crate) async fn issue_token(ctx: AppCtx) -> Result<Json<TokenResponse>, AppErr> {
    let app = ctx
        .config::<AppConfig>()
        .map_err(|error| logged(INTERNAL, "application configuration unavailable", error))?;
    if !app.demo_token_issuer {
        return Err(AppErr::new(StatusCode::NOT_FOUND, "route not found"));
    }
    let auth = ctx
        .config::<AuthConfig>()
        .map_err(|error| logged(INTERNAL, "authentication configuration unavailable", error))?;
    let key = auth
        .jwt
        .keys
        .first()
        .ok_or_else(|| internal("JWT signing key unavailable"))?;
    if key.algorithm != JwtAlgorithm::Hs256 {
        return Err(internal("example token issuer requires HS256"));
    }
    let JwtKeyMaterial::HmacBase64 { value } = &key.material else {
        return Err(internal("example token issuer requires an HMAC key"));
    };
    let issuer = auth
        .jwt
        .issuers
        .first()
        .ok_or_else(|| internal("JWT issuer unavailable"))?;
    let audience = auth
        .jwt
        .audiences
        .first()
        .ok_or_else(|| internal("JWT audience unavailable"))?;
    let mut header = Header::new(Algorithm::HS256);
    header.kid.clone_from(&key.kid);
    let expires_in = 600;
    let claims = Claims {
        sub: "1001",
        tenant: "example",
        role: "admin",
        iss: issuer,
        aud: audience,
        exp: kxed_plugin_auth::jsonwebtoken::get_current_timestamp() + expires_in,
    };
    let encoding = EncodingKey::from_base64_secret(value.expose_secret())
        .map_err(|error| logged(INTERNAL, "JWT signing key is invalid", error))?;
    let access_token = encode(&header, &claims, &encoding)
        .map_err(|error| logged(INTERNAL, "JWT signing failed", error))?;
    Ok(Json(TokenResponse {
        access_token,
        token_type: "Bearer",
        expires_in,
    }))
}

pub(crate) async fn session_visits(session: Session) -> Result<Json<VisitCount>, AppErr> {
    let visits = session
        .get::<u64>("visits")
        .await
        .map_err(|error| logged(INTERNAL, "session read failed", error))?
        .unwrap_or_default()
        .saturating_add(1);
    session
        .insert("visits", visits)
        .await
        .map_err(|error| logged(INTERNAL, "session write failed", error))?;
    Ok(Json(VisitCount { visits }))
}

pub(crate) async fn cache_put(
    Path(key): Path<String>,
    ctx: AppCtx,
    Json(input): Json<CacheInput>,
) -> Result<Json<CacheOutput>, AppErr> {
    let cache = cache(&ctx)?;
    cache
        .insert(key.as_str(), input.value.as_bytes())
        .await
        .map_err(cache_failed)?;
    Ok(Json(CacheOutput {
        key,
        value: input.value,
    }))
}

pub(crate) async fn cache_get(
    Path(key): Path<String>,
    ctx: AppCtx,
) -> Result<Json<CacheOutput>, AppErr> {
    let cache = cache(&ctx)?;
    let value = cache
        .get(&key)
        .await
        .map_err(cache_failed)?
        .ok_or_else(|| AppErr::new(StatusCode::NOT_FOUND, "cache entry not found"))?;
    Ok(Json(CacheOutput {
        key,
        value: String::from_utf8_lossy(&value).into_owned(),
    }))
}

pub(crate) async fn database_health(ctx: AppCtx) -> Result<&'static str, AppErr> {
    let connection = ctx
        .state::<DatabaseConnection>()
        .ok_or_else(|| internal("database connection unavailable"))?;
    connection
        .ping()
        .await
        .map_err(|error| logged(INTERNAL, "database health check failed", error))?;
    Ok("database ready\n")
}

pub(crate) async fn private_profile(ctx: AppCtx) -> Result<Json<Profile>, AppErr> {
    let identity = ctx
        .identity()
        .ok_or_else(|| AppErr::new(StatusCode::UNAUTHORIZED, "identity unavailable"))?;
    Ok(Json(Profile {
        subject: identity.subject().to_owned(),
        tenant: identity.tenant().unwrap_or_default().to_owned(),
        scheme: identity.scheme().to_owned(),
    }))
}

fn cache(ctx: &AppCtx) -> Result<Arc<Cache>, AppErr> {
    ctx.state::<Cache>()
        .ok_or_else(|| internal("cache unavailable"))
}

fn cache_failed(error: CacheError) -> AppErr {
    match error {
        CacheError::ValueTooLarge => {
            AppErr::new(StatusCode::PAYLOAD_TOO_LARGE, "cache value is too large")
        }
        CacheError::KeyTooLarge => AppErr::new(StatusCode::URI_TOO_LONG, "cache key is too long"),
        _ => AppErr::new(StatusCode::SERVICE_UNAVAILABLE, "cache unavailable"),
    }
}

fn internal(message: &'static str) -> AppErr {
    AppErr::internal(message)
}
