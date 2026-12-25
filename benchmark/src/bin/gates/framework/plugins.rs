use super::http;
use kxed::app::{AppCtxAccess as _, Running};
use kxed::auth::{
    Authorizer, AuthzDecision, AuthzError, AuthzRequest, BoxFuture, DenyReason, FilterPlan,
    FilterRequest,
};
use kxed::config::{ConfigLoader, ConfigRepository, ExposeSecret};
use kxed::http::{RequestContext, Router};
use kxed::plugin::LifecyclePhase;
use kxed::plugins::auth::jsonwebtoken::{
    Algorithm, EncodingKey, Header, encode, get_current_timestamp,
};
use kxed::plugins::auth::{
    AuthConfig, AuthGuard, AuthGuards, AuthPlugin, AuthPolicy, AuthPrincipal, AuthSessions,
    LoginOptions, MemoryAuthStore,
};
use kxed::plugins::security::SecurityConfig;
use kxed::plugins::session::{Session, SessionConfig};
use kxed::prelude::Serialize;
use kxed::prelude::*;
use std::net::SocketAddr;
use std::sync::Arc;

pub(super) const JWT_KEY_BASE64: &str =
    "MDEyMzQ1Njc4OWFiY2RlZjAxMjM0NTY3ODlhYmNkZWYwMTIzNDU2Nzg5YWJjZGVmMDEyMzQ1Njc4OWFiY2RlZg==";
const JWT_KEY: &[u8] = b"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

pub(super) const ADMIN_PATH: &str = "/admin/report";
pub(super) const USER_PATH: &str = "/user/report";
pub(super) const ADMIN_PERMISSION: &str = "report:view";
pub(super) const USER_PERMISSION: &str = "profile:view";
/// 两个 guard 都只给这个 subject 发权限；同一 subject 在两个 guard 里是不同用户。
const PERMITTED_SUBJECT: &str = "1001";
const DENIED_SUBJECT: &str = "2002";

pub(super) struct PluginMeasurement {
    ready_plugins: usize,
}

struct SubjectAuthorizer;

impl Authorizer for SubjectAuthorizer {
    fn inspect<'a>(
        &'a self,
        request: &'a AuthzRequest,
    ) -> BoxFuture<'a, Result<AuthzDecision, AuthzError>> {
        let allowed = request.principal.id() == PERMITTED_SUBJECT
            && matches!(request.action.as_str(), ADMIN_PERMISSION | USER_PERMISSION);
        Box::pin(async move {
            Ok(if allowed {
                AuthzDecision::allow(vec!["bench-permit".into()], 0)
            } else {
                AuthzDecision::deny(Vec::new(), DenyReason::NoMatchingPermit, 0)
            })
        })
    }

    fn plan_filter<'a>(
        &'a self,
        _request: &'a FilterRequest,
    ) -> BoxFuture<'a, Result<FilterPlan, AuthzError>> {
        Box::pin(async { Ok(FilterPlan::DenyAll) })
    }
}

/// 默认 guard 用内存 `AuthStore` 签发有状态 token，admin guard 只接受 JWT。
pub(super) fn build_auth_plugin() -> Result<AuthPlugin, String> {
    let store = MemoryAuthStore::new(16).map_err(|error| error.to_string())?;
    let admin = AuthGuard::new("admin").map_err(|error| error.to_string())?;
    Ok(AuthPlugin::new()
        .with_store(store, kxed_bench::authz::Accounts)
        .with_authorizer(Arc::new(SubjectAuthorizer))
        .guard(admin))
}

#[derive(Serialize)]
struct Claims<'a> {
    sub: &'a str,
    iss: &'a str,
    aud: &'a str,
    exp: u64,
}

pub(super) fn configure_routes(router: &mut Router) {
    router
        .get("/session", session_counter)
        .get("/private", identity)
        .get(ADMIN_PATH, admin_report)
        .get(USER_PATH, user_report);
}

pub(super) fn verify_config(repository: &ConfigRepository) -> Result<(), String> {
    let security = repository
        .config::<SecurityConfig>()
        .map_err(|error| error.to_string())?;
    let cached = repository
        .config::<SecurityConfig>()
        .map_err(|error| error.to_string())?;
    if !Arc::ptr_eq(&security, &cached) {
        return Err("typed config section was rebuilt instead of cached".into());
    }
    let auth = repository
        .config::<AuthConfig>()
        .map_err(|error| error.to_string())?;
    let session = repository
        .config::<SessionConfig>()
        .map_err(|error| error.to_string())?;
    if auth.default_policy != AuthPolicy::Required || session.max_record_bytes != 16_384 {
        return Err("framework plugin config differed from the release contract".into());
    }
    let invalid = ConfigLoader::testing()
        .with_override("security.rate_limit.window_seconds", 60)
        .and_then(ConfigLoader::load)
        .map_err(|error| error.to_string())?;
    if invalid.config::<SecurityConfig>().is_ok() {
        return Err("typed config accepted an unknown nested field".into());
    }
    Ok(())
}

pub(super) async fn run(
    running: &Running,
    http_addr: SocketAddr,
) -> Result<PluginMeasurement, String> {
    if running.lifecycle_phase() != LifecyclePhase::Ready {
        return Err("framework lifecycle did not reach ready".into());
    }
    let statuses = running.plugin_statuses();
    if statuses
        .iter()
        .any(|status| !status.ready || status.failure_count != 0)
    {
        return Err("a framework plugin was not ready".into());
    }
    for plugin in ["SecurityPlugin", "SessionPlugin", "AuthPlugin"] {
        if !statuses
            .iter()
            .any(|status| status.plugin.ends_with(plugin))
        {
            return Err(format!("framework omitted {plugin}"));
        }
    }
    verify_security_and_session(http_addr).await?;
    verify_auth(http_addr).await?;
    let guards = running
        .state::<AuthGuards>()
        .ok_or_else(|| "AuthGuards missing from framework assembly".to_string())?;
    let users = guards
        .get(guards.default_guard().as_str())
        .ok_or_else(|| "default guard published no AuthSessions".to_string())?;
    verify_admin_guard(http_addr, users).await?;
    verify_default_guard(http_addr, users).await?;
    Ok(PluginMeasurement {
        ready_plugins: statuses.len(),
    })
}

async fn verify_security_and_session(http_addr: SocketAddr) -> Result<(), String> {
    let first = http::request(http_addr, "/session", &[]).await?;
    if first.status != 200 || first.body != "0" {
        return Err("memory session did not create the first counter value".into());
    }
    for header in [
        "content-security-policy",
        "x-content-type-options",
        "referrer-policy",
    ] {
        if first.header(header).is_none() {
            return Err(format!("security response omitted {header}"));
        }
    }
    if first.header("strict-transport-security").is_some() {
        return Err(
            "plain HTTP security response unexpectedly sent strict-transport-security".into(),
        );
    }
    let set_cookie = first
        .header("set-cookie")
        .ok_or_else(|| "session response omitted Set-Cookie".to_owned())?;
    for attribute in ["HttpOnly", "Secure", "SameSite=Strict"] {
        if !set_cookie.contains(attribute) {
            return Err(format!("session cookie omitted {attribute}"));
        }
    }
    let cookie = set_cookie
        .split(';')
        .next()
        .ok_or_else(|| "session cookie was empty".to_owned())?;
    let second = http::request(http_addr, "/session", &[("Cookie", cookie)]).await?;
    if second.status != 200 || second.body != "1" {
        return Err("memory session did not reload its bounded record".into());
    }
    Ok(())
}

async fn verify_auth(http_addr: SocketAddr) -> Result<(), String> {
    let missing = http::request(http_addr, "/private", &[]).await?;
    if missing.status != 401 || missing.header("www-authenticate").is_none() {
        return Err("authentication did not fail closed without credentials".into());
    }
    let authenticated = get_as(http_addr, "/private", &jwt_bearer(PERMITTED_SUBJECT)?).await?;
    if authenticated.status != 200 || authenticated.body != PERMITTED_SUBJECT {
        return Err("authentication did not publish the framework identity".into());
    }
    Ok(())
}

/// 默认 guard 的同一 subject 不是该路径 primary guard 的身份，认证层按缺身份返回 401。
async fn verify_admin_guard(http_addr: SocketAddr, users: &AuthSessions) -> Result<(), String> {
    let allowed = get_as(http_addr, ADMIN_PATH, &jwt_bearer(PERMITTED_SUBJECT)?).await?;
    if allowed.status != 200 || allowed.body != PERMITTED_SUBJECT {
        return Err("authorization did not allow a permitted admin identity".into());
    }
    let denied = get_as(http_addr, ADMIN_PATH, &jwt_bearer(DENIED_SUBJECT)?).await?;
    if denied.status != 403 {
        return Err("authorization did not reject a permission-less admin identity".into());
    }
    let crossed = get_as(
        http_addr,
        ADMIN_PATH,
        &user_bearer(users, PERMITTED_SUBJECT).await?,
    )
    .await?;
    if crossed.status != 401 {
        return Err("a default-guard identity was accepted on an admin-guard path".into());
    }
    Ok(())
}

/// 该路径对认证层匿名可达，无凭据时的 401 只能来自 AuthPlugin 挂载的 Authorizer 缺身份分支。
async fn verify_default_guard(http_addr: SocketAddr, users: &AuthSessions) -> Result<(), String> {
    let anonymous = http::request(http_addr, USER_PATH, &[]).await?;
    if anonymous.status != 401 {
        return Err("authorization admitted a request without an identity".into());
    }
    let allowed = get_as(
        http_addr,
        USER_PATH,
        &user_bearer(users, PERMITTED_SUBJECT).await?,
    )
    .await?;
    if allowed.status != 200 || allowed.body != PERMITTED_SUBJECT {
        return Err("default guard GuardAccess did not grant its permission".into());
    }
    let denied = get_as(
        http_addr,
        USER_PATH,
        &user_bearer(users, DENIED_SUBJECT).await?,
    )
    .await?;
    if denied.status != 403 {
        return Err("authorization did not reject a permission-less user identity".into());
    }
    Ok(())
}

async fn get_as(addr: SocketAddr, path: &str, bearer: &str) -> Result<http::Response, String> {
    http::request(addr, path, &[("Authorization", bearer)]).await
}

async fn user_bearer(users: &AuthSessions, subject: &str) -> Result<String, String> {
    let issued = users
        .issue_token(
            AuthPrincipal::new(subject),
            LoginOptions {
                abilities: vec!["*".to_string()],
                ..LoginOptions::default()
            },
        )
        .await
        .map_err(|error| error.to_string())?;
    Ok(format!("Bearer {}", issued.token.expose_secret()))
}

fn jwt_bearer(sub: &str) -> Result<String, String> {
    let mut header = Header::new(Algorithm::HS256);
    header.kid = Some("bench".into());
    let token = encode(
        &header,
        &Claims {
            sub,
            iss: "https://issuer.example",
            aud: "kxed-bench",
            exp: get_current_timestamp() + 300,
        },
        &EncodingKey::from_secret(JWT_KEY).map_err(|error| error.to_string())?,
    )
    .map_err(|error| error.to_string())?;
    Ok(format!("Bearer {token}"))
}

async fn session_counter(session: Session) -> Result<String, kxed::axum::http::StatusCode> {
    let value = session
        .get::<u64>("counter")
        .await
        .map_err(|_| kxed::axum::http::StatusCode::INTERNAL_SERVER_ERROR)?
        .unwrap_or(0);
    session
        .insert("counter", value + 1)
        .await
        .map_err(|_| kxed::axum::http::StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(value.to_string())
}

async fn identity(context: RequestContext) -> String {
    context
        .identity()
        .map(|identity| identity.subject().to_owned())
        .unwrap_or_else(|| "anonymous".into())
}

async fn authorize_subject(ctx: AppCtx, permission: &'static str) -> Result<String, AppErr> {
    let identity = ctx.identity().ok_or_else(AppErr::unauthorized)?;
    let principal = ctx.auth().principal().ok_or_else(AppErr::unauthorized)?;
    let req = AuthzRequest::new(principal, permission).with_context(ctx.auth().auth_context());
    ctx.auth().authorize_request(&req).await?;
    Ok(identity.subject().to_owned())
}

async fn admin_report(ctx: AppCtx) -> Result<String, AppErr> {
    authorize_subject(ctx, ADMIN_PERMISSION).await
}

async fn user_report(ctx: AppCtx) -> Result<String, AppErr> {
    authorize_subject(ctx, USER_PERMISSION).await
}

pub(super) fn print(measurement: &PluginMeasurement) {
    println!(
        "F0 lifecycle=ready config=typed-cache security=active session=persistent auth=verified authz=verified guard_access=default,admin plugins={}",
        measurement.ready_plugins
    );
}
