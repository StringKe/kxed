use crate::auth::jsonwebtoken::{encode, Algorithm, EncodingKey, Header};
use crate::auth::{AuthPlugin, AuthPolicy};
use axum::body::Body;
use axum::extract::{Path, Request};
use axum::http::header::AUTHORIZATION;
use axum::http::{HeaderValue, StatusCode};
use axum::middleware::Next;
use axum::response::Response;
use axum::routing::get;
use axum::Router;
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use http_body_util::BodyExt;
use kxed_core::plugin::{
    AppState, Plugin, PluginDeclaration, PluginManager, PluginResult, PluginRun, PublicHttpGraphs,
    SealedHttpPipeline,
};
use kxed_core::{ConfigLoader, ConfigRepository, Identity, ProcessTopology, RequestContext};
use serde::Serialize;
use serde_json::json;
use std::sync::{Arc, Mutex};

pub(super) const KEY: &[u8; 64] =
    b"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

type Pipeline = Arc<Mutex<Option<SealedHttpPipeline>>>;

struct SealPipeline(Pipeline);

impl Plugin for SealPipeline {
    fn declare(&self, dependencies: &mut PluginDeclaration) {
        dependencies.require::<AuthPlugin>();
    }

    async fn ready(&mut self, ctx: PluginRun) -> PluginResult {
        *self.0.lock().unwrap() = Some(ctx.seal_http_pipeline()?);
        Ok(())
    }
}

#[derive(Serialize)]
struct Claims<'a> {
    sub: &'a str,
    tenant: &'a str,
    role: &'a str,
    iss: &'a str,
    aud: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    exp: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    nbf: Option<u64>,
}

pub(super) fn repository(
    default_policy: AuthPolicy,
    anonymous_paths: &[&str],
    max_bearer_bytes: usize,
) -> ConfigRepository {
    loader(default_policy, anonymous_paths, max_bearer_bytes)
        .load()
        .unwrap()
}

pub(super) fn loader(
    default_policy: AuthPolicy,
    anonymous_paths: &[&str],
    max_bearer_bytes: usize,
) -> ConfigLoader {
    let policy = match default_policy {
        AuthPolicy::Anonymous => "anonymous",
        AuthPolicy::Required => "required",
    };
    ConfigLoader::testing()
        .with_override("audit.actor_id_type", "varchar")
        .unwrap()
        .with_override("auth.default_policy", policy)
        .unwrap()
        .with_override("auth.anonymous_paths", anonymous_paths)
        .unwrap()
        .with_override("auth.max_bearer_bytes", max_bearer_bytes)
        .unwrap()
        .with_override(
            "auth.jwt",
            json!({
                "enabled": true,
                "issuers": ["https://issuer.example"],
                "audiences": ["kxed-api"],
                "clock_skew": "30s",
                "reject_expiring_in_less_than": "0s",
                "require_expiration": true,
                "validate_not_before": true,
                "require_not_before": false,
                "require_type": true,
                "tenant_claim": "tenant",
                "metadata_claims": [
                    {"name": "role", "claim": "role", "required": true}
                ],
                "keys": [{
                    "kid": "main",
                    "algorithm": "HS256",
                    "material": {
                        "format": "hmac_base64",
                        "value": STANDARD.encode(KEY)
                    }
                }]
            }),
        )
        .unwrap()
}

pub(super) async fn boot(repository: ConfigRepository) -> (Router, PluginManager) {
    boot_with(repository, AuthPlugin::new()).await
}

pub(super) async fn boot_with(
    repository: ConfigRepository,
    plugin: AuthPlugin,
) -> (Router, PluginManager) {
    let pipeline = Arc::new(Mutex::new(None));
    let mut manager = PluginManager::new();
    manager.provide_framework_state(repository).unwrap();
    manager
        .provide_framework_state(ProcessTopology::single_process())
        .unwrap();
    manager.register(SealPipeline(pipeline.clone())).unwrap();
    manager.register(plugin).unwrap();
    manager.boot().await.unwrap();
    let sealed = pipeline.lock().unwrap().take().unwrap();
    let routes = Router::new()
        .route("/private", get(who))
        .route("/identities", get(identities))
        .route("/private/login", get(who))
        .route("/private/expiry", get(expiry))
        .route("/private/credential", get(credential))
        .route("/files/{name}", get(file));
    let (router, websocket) = sealed
        .apply(PublicHttpGraphs::new(routes, None))
        .into_parts();
    assert!(websocket.is_none());
    (router.layer(axum::middleware::from_fn(context)), manager)
}

pub(super) fn token(algorithm: Algorithm, key: &[u8], kid: Option<&str>) -> String {
    token_for(algorithm, key, kid, "https://issuer.example", "kxed-api")
}

pub(super) fn token_for(
    algorithm: Algorithm,
    key: &[u8],
    kid: Option<&str>,
    issuer: &str,
    audience: &str,
) -> String {
    token_with_window(algorithm, key, kid, issuer, audience, Some(600), None)
}

// 过期、未生效与缺 exp 的拒绝路径都靠相对当前时刻的有符号偏移构造；配置的 clock_skew 是 30s，偏移必须更大。
pub(super) fn token_with_window(
    algorithm: Algorithm,
    key: &[u8],
    kid: Option<&str>,
    issuer: &str,
    audience: &str,
    exp_offset: Option<i64>,
    nbf_offset: Option<i64>,
) -> String {
    let mut header = Header::new(algorithm);
    header.kid = kid.map(str::to_owned);
    let shifted = |offset: i64| {
        u64::try_from(i64::try_from(jsonwebtoken::get_current_timestamp()).unwrap() + offset)
            .unwrap()
    };
    encode(
        &header,
        &Claims {
            sub: "alice",
            tenant: "tenant-a",
            role: "admin",
            iss: issuer,
            aud: audience,
            exp: exp_offset.map(shifted),
            nbf: nbf_offset.map(shifted),
        },
        &EncodingKey::from_secret(key).unwrap(),
    )
    .unwrap()
}

pub(super) fn request(path: &str, token: Option<&str>) -> Request {
    let mut builder = Request::builder().uri(path);
    if let Some(token) = token {
        builder = builder.header(AUTHORIZATION, format!("Bearer {token}"));
    }
    builder.body(Body::empty()).unwrap()
}

pub(super) fn add_bearer(request: &mut Request, value: &str) {
    request
        .headers_mut()
        .append(AUTHORIZATION, HeaderValue::from_str(value).unwrap());
}

pub(super) async fn response_body(response: Response) -> (StatusCode, String) {
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (status, String::from_utf8(bytes.to_vec()).unwrap())
}

pub(super) async fn context(mut request: Request, next: Next) -> Response {
    let context = RequestContext::new("test", AppState::default());
    if request.headers().contains_key("x-existing-identity") {
        context
            .set_identity(Arc::new(
                Identity::new(super::stateful::user(), "session-user", "session").unwrap(),
            ))
            .unwrap();
    }
    request.extensions_mut().insert(context);
    next.run(request).await
}

async fn expiry(context: RequestContext) -> String {
    context
        .identity()
        .and_then(|identity| identity.expires_at())
        .map_or_else(String::new, |expires_at| {
            let since = expires_at.duration_since(std::time::UNIX_EPOCH).unwrap();
            since.as_secs().to_string()
        })
}

async fn credential(context: RequestContext) -> String {
    context
        .identity()
        .and_then(|identity| identity.credential_id().map(str::to_owned))
        .unwrap_or_default()
}

async fn file(Path(name): Path<String>, context: RequestContext) -> String {
    format!("{name}|{}", who(context).await)
}

async fn identities(context: RequestContext) -> String {
    let set = context.identities().into_iter().flat_map(|set| set.iter());
    let mut entries = set
        .map(|identity| format!("{}:{}", identity.guard(), identity.subject()))
        .collect::<Vec<_>>();
    entries.sort();
    entries.join(",")
}

async fn who(context: RequestContext) -> String {
    context.identity().map_or_else(
        || "anonymous".to_owned(),
        |identity| {
            format!(
                "{}|{}|{}",
                identity.subject(),
                identity.tenant().unwrap_or(""),
                identity.metadata("role").unwrap_or("")
            )
        },
    )
}
