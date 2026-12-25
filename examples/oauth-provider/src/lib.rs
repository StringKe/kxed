//! 最小可运行 OAuth 2.1 / OIDC 1.0 / Device Code 服务端与受保护资源端示例。

#[cfg(test)]
mod tests;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use kxed::http::extract::Query;
use kxed::http::header::{COOKIE, LOCATION, SET_COOKIE};
use kxed::http::response::{IntoResponse, Json, Response};
use kxed::http::{Extensions, HeaderMap, HeaderValue, Router, StatusCode};
use kxed::plugins::auth::provider::{
    AuthenticatedSubject, LogoutOutcome, OAuthBearer, OAuthProviderPlugin, OAuthResourceConfig,
    OAuthResourceLayer, OAuthResourceVerifier, OAuthSubjectSource, SigningKey, SigningKeySet,
    SubjectClaims, SubjectFuture,
};
use kxed::prelude::*;
use kxed::serde_json::json;
use std::collections::HashMap;
use std::time::{SystemTime, UNIX_EPOCH};

const ISSUER: &str = "http://127.0.0.1:8080";
const MCP_RESOURCE: &str = "http://127.0.0.1:8080/api/mcp";

/// 演示用主体桥接：从 `demo_user` Cookie 或 `x-demo-user` 请求头解析当前登录主体。
#[derive(Clone, Default)]
pub struct DemoSubjectSource;

impl OAuthSubjectSource for DemoSubjectSource {
    fn resolve_session<'a>(
        &'a self,
        headers: &'a HeaderMap,
        _extensions: &'a Extensions,
    ) -> SubjectFuture<'a, Option<AuthenticatedSubject>> {
        Box::pin(async move {
            let user = extract_demo_user(headers);
            let Some(user_id) = user else {
                return Ok(None);
            };
            let now = unix_now();
            Ok(Some(
                AuthenticatedSubject::new(user_id.clone(), now)
                    .with_sid(format!("demo_sid_{user_id}"))
                    .with_acr("urn:kxed:demo:loa1")
                    .with_amr(vec!["pwd".to_owned()])
                    .with_tenant("demo-tenant"),
            ))
        })
    }

    fn login_redirect_url(&self, authorize_return_to: &str, _force_login: bool) -> String {
        let encoded: String =
            form_urlencoded::byte_serialize(authorize_return_to.as_bytes()).collect();
        format!("/demo/login?user=alice&return_to={encoded}")
    }

    fn load_subject_claims<'a>(
        &'a self,
        subject: &'a str,
        _scopes: &'a [String],
        _client_id: &'a str,
    ) -> SubjectFuture<'a, Option<SubjectClaims>> {
        Box::pin(async move {
            let mut claims = SubjectClaims::new(subject);
            claims.name = Some(format!("Demo User ({subject})"));
            claims.preferred_username = Some(subject.to_owned());
            claims.email = Some(format!("{subject}@example.local"));
            claims.email_verified = Some(true);
            claims
                .extra
                .insert("department".to_owned(), json!("engineering"));
            Ok(Some(claims))
        })
    }

    fn end_local_session<'a>(
        &'a self,
        _headers: &'a HeaderMap,
        _extensions: &'a Extensions,
        _subject: &'a str,
        _sid: Option<&'a str>,
    ) -> SubjectFuture<'a, LogoutOutcome> {
        Box::pin(async move {
            Ok(LogoutOutcome {
                response_headers: vec![(
                    SET_COOKIE,
                    HeaderValue::from_static("demo_user=; Max-Age=0; Path=/; HttpOnly"),
                )],
            })
        })
    }
}

/// 组装带 OAuth 2.1 / OIDC / Device Code 与受保护资源端点的示例应用。
pub fn app(loader: ConfigLoader) -> kxed::Result<App> {
    let keys = generate_ephemeral_es256_keys()?;
    let loader = loader
        .with_override(
            "oauth_provider",
            json!({
                "enabled": true,
                "issuer": ISSUER,
                "allow_insecure_http": true,
                "scopes_supported": ["openid", "profile", "email", "offline_access", "mcp:read"],
                "protected_resource": {
                    "enabled": true,
                    "resource": MCP_RESOURCE,
                    "scopes_supported": ["openid", "profile", "mcp:read"]
                },
                "clients": [
                    {
                        "client_id": "demo-web",
                        "client_name": "Demo Web App",
                        "client_secret": "demo-secret",
                        "redirect_uris": ["http://127.0.0.1:8080/demo/callback"],
                        "post_logout_redirect_uris": ["http://127.0.0.1:8080/demo/logged-out"],
                        "grant_types": [
                            "authorization_code",
                            "refresh_token",
                            "client_credentials",
                            "urn:ietf:params:oauth:grant-type:device_code"
                        ],
                        "response_types": ["code"],
                        "allowed_scopes": ["openid", "profile", "email", "offline_access", "mcp:read"],
                        "skip_consent": true,
                        "access_token_format": "jwt",
                        "audiences": [MCP_RESOURCE]
                    },
                    {
                        "client_id": "demo-cli",
                        "client_name": "Demo CLI",
                        "redirect_uris": ["http://127.0.0.1:41234/callback"],
                        "grant_types": [
                            "authorization_code",
                            "refresh_token",
                            "urn:ietf:params:oauth:grant-type:device_code"
                        ],
                        "response_types": ["code"],
                        "allowed_scopes": ["openid", "profile", "offline_access", "mcp:read"],
                        "skip_consent": false,
                        "access_token_format": "jwt",
                        "audiences": [MCP_RESOURCE]
                    }
                ]
            }),
        )
        .map_err(|err| AppErr::internal(err.to_string()))?;

    let resource_cfg = OAuthResourceConfig::new(ISSUER, MCP_RESOURCE)
        .with_required_scopes(vec!["mcp:read".to_owned()])
        .with_resource_metadata_url(format!("{ISSUER}/.well-known/oauth-protected-resource"));
    let verifier = OAuthResourceVerifier::with_local_keys(resource_cfg, keys.verifying_set());

    let mut protected = Router::new();
    protected
        .route("/api/mcp/tools", get(mcp_tools))
        .layer(OAuthResourceLayer::new(verifier));
    let protected = protected.into_http().map_err(AppErr::internal)?;

    let mut demo_routes = Router::new();
    demo_routes
        .route("/demo/login", get(demo_login))
        .route("/demo/callback", get(demo_callback))
        .route("/demo/logged-out", get(demo_logged_out))
        .merge_http(protected);
    let demo_routes = demo_routes.into_http().map_err(AppErr::internal)?;

    Ok(App::new()
        .config(loader)
        .plugin(OAuthProviderPlugin::new(DemoSubjectSource).with_signing_keys(keys))
        .http_router(demo_routes))
}

async fn demo_login(Query(q): Query<HashMap<String, String>>) -> Response {
    let user = q
        .get("user")
        .filter(|v| !v.is_empty() && v.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
        .cloned()
        .unwrap_or_else(|| "alice".to_owned());
    let target = q
        .get("return_to")
        .filter(|v| v.starts_with('/') && !v.starts_with("//"))
        .cloned()
        .unwrap_or_else(|| "/.well-known/openid-configuration".to_owned());
    let mut headers = HeaderMap::new();
    if let Ok(cookie) = HeaderValue::from_str(&format!("demo_user={user}; Path=/; HttpOnly")) {
        headers.insert(SET_COOKIE, cookie);
    }
    if let Ok(loc) = HeaderValue::from_str(&target) {
        headers.insert(LOCATION, loc);
    }
    (StatusCode::SEE_OTHER, headers).into_response()
}

async fn demo_callback(Query(q): Query<HashMap<String, String>>) -> impl IntoResponse {
    Json(json!({
        "code": q.get("code"),
        "state": q.get("state"),
        "error": q.get("error"),
    }))
}

async fn demo_logged_out() -> impl IntoResponse {
    Json(json!({ "status": "logged_out" }))
}

async fn mcp_tools(OAuthBearer(token): OAuthBearer) -> impl IntoResponse {
    Json(json!({
        "subject": token.subject,
        "client_id": token.client_id,
        "scopes": token.scopes,
        "tenant": token.tenant,
        "tools": ["orders.read", "inventory.search"]
    }))
}

fn extract_demo_user(headers: &HeaderMap) -> Option<String> {
    if let Some(val) = headers.get("x-demo-user").and_then(|v| v.to_str().ok()) {
        let trimmed = val.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_owned());
        }
    }
    let cookie = headers.get(COOKIE)?.to_str().ok()?;
    for pair in cookie.split(';') {
        let mut parts = pair.trim().splitn(2, '=');
        if parts.next() == Some("demo_user") {
            let value = parts.next().unwrap_or_default().trim();
            if !value.is_empty() {
                return Some(value.to_owned());
            }
        }
    }
    None
}

fn generate_ephemeral_es256_keys() -> kxed::Result<SigningKeySet> {
    let doc = ring::signature::EcdsaKeyPair::generate_pkcs8(
        &ring::signature::ECDSA_P256_SHA256_FIXED_SIGNING,
        &ring::rand::SystemRandom::new(),
    )
    .map_err(|_| AppErr::internal("failed to generate demo ES256 key"))?;
    let pem = format!(
        "-----BEGIN PRIVATE KEY-----\n{}\n-----END PRIVATE KEY-----\n",
        STANDARD.encode(doc.as_ref())
    );
    let current = SigningKey::from_ec_p256_pem(Some("demo-es256-v1".to_owned()), &pem)
        .map_err(|err| AppErr::internal(err.to_string()))?;
    Ok(SigningKeySet::new(current, vec![]).map_err(|err| AppErr::internal(err.to_string()))?)
}

fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}
