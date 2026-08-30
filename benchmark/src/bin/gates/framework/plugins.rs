use super::http;
use kxed::plugin::LifecyclePhase;
use kxed::plugins::auth::jsonwebtoken::{
    encode, get_current_timestamp, Algorithm, EncodingKey, Header,
};
use kxed::plugins::auth::{AuthConfig, AuthPolicy};
use kxed::plugins::security::SecurityConfig;
use kxed::plugins::session::{Session, SessionConfig};
use kxed::serde::Serialize;
use kxed::{ConfigLoader, ConfigRepository, RequestContext, Router, Running};
use std::net::SocketAddr;
use std::sync::Arc;

pub(super) const JWT_KEY_BASE64: &str =
    "MDEyMzQ1Njc4OWFiY2RlZjAxMjM0NTY3ODlhYmNkZWYwMTIzNDU2Nzg5YWJjZGVmMDEyMzQ1Njc4OWFiY2RlZg==";
const JWT_KEY: &[u8] = b"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

pub(super) struct PluginMeasurement {
    ready_plugins: usize,
}

#[derive(Serialize)]
#[serde(crate = "kxed::serde")]
struct Claims<'a> {
    sub: &'a str,
    iss: &'a str,
    aud: &'a str,
    exp: u64,
}

pub(super) fn configure_routes(router: &mut Router) {
    router
        .get("/session", session_counter)
        .get("/private", identity);
}

pub(super) fn verify_config(repository: &ConfigRepository) -> Result<(), String> {
    let security = repository
        .section::<SecurityConfig>()
        .map_err(|error| error.to_string())?;
    let cached = repository
        .section::<SecurityConfig>()
        .map_err(|error| error.to_string())?;
    if !Arc::ptr_eq(&security, &cached) {
        return Err("typed config section was rebuilt instead of cached".into());
    }
    let auth = repository
        .section::<AuthConfig>()
        .map_err(|error| error.to_string())?;
    let session = repository
        .section::<SessionConfig>()
        .map_err(|error| error.to_string())?;
    if auth.default_policy != AuthPolicy::Required || session.max_record_bytes != 16_384 {
        return Err("framework plugin config differed from the release contract".into());
    }
    let invalid = ConfigLoader::testing()
        .with_override("security.rate_limit.window_seconds", 60)
        .and_then(ConfigLoader::load)
        .map_err(|error| error.to_string())?;
    if invalid.section::<SecurityConfig>().is_ok() {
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
        "strict-transport-security",
        "x-content-type-options",
    ] {
        if first.header(header).is_none() {
            return Err(format!("security response omitted {header}"));
        }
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
    let token = token()?;
    let authorization = format!("Bearer {token}");
    let authenticated = http::request(
        http_addr,
        "/private",
        &[("Authorization", authorization.as_str())],
    )
    .await?;
    if authenticated.status != 200 || authenticated.body != "benchmark-user" {
        return Err("authentication did not publish the framework identity".into());
    }
    Ok(())
}

fn token() -> Result<String, String> {
    let mut header = Header::new(Algorithm::HS256);
    header.kid = Some("bench".into());
    encode(
        &header,
        &Claims {
            sub: "benchmark-user",
            iss: "https://issuer.example",
            aud: "kxed-bench",
            exp: get_current_timestamp() + 300,
        },
        &EncodingKey::from_secret(JWT_KEY),
    )
    .map_err(|error| error.to_string())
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

pub(super) fn print(measurement: &PluginMeasurement) {
    println!(
        "F0 lifecycle=ready config=typed-cache security=active session=persistent auth=verified plugins={}",
        measurement.ready_plugins
    );
}
