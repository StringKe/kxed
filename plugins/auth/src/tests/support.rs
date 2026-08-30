use crate::{AuthPlugin, AuthPolicy};
use axum::body::Body;
use axum::extract::Request;
use axum::http::header::AUTHORIZATION;
use axum::http::{HeaderValue, StatusCode};
use axum::middleware::Next;
use axum::response::Response;
use axum::routing::get;
use axum::Router;
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use http_body_util::BodyExt;
use jsonwebtoken::{encode, Algorithm, EncodingKey, Header};
use kxed_core::plugin::{
    AppState, Plugin, PluginDependencies, PluginFuture, PluginManager, PluginReady,
    PublicHttpGraphs, SealedHttpPipeline,
};
use kxed_core::{ConfigLoader, ConfigRepository, Identity, RequestContext};
use serde::Serialize;
use serde_json::json;
use std::sync::{Arc, Mutex};

pub(super) const KEY: &[u8; 64] =
    b"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

type Pipeline = Arc<Mutex<Option<SealedHttpPipeline>>>;

struct SealPipeline(Pipeline);

impl Plugin for SealPipeline {
    fn dependencies(&self, dependencies: &mut PluginDependencies) {
        dependencies.require::<AuthPlugin>();
    }

    fn ready<'a>(&'a mut self, ctx: PluginReady) -> PluginFuture<'a> {
        Box::pin(async move {
            *self.0.lock().unwrap() = Some(ctx.seal_http_pipeline()?);
            Ok(())
        })
    }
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

pub(super) fn repository(
    default_policy: AuthPolicy,
    anonymous_paths: &[&str],
    max_bearer_bytes: usize,
) -> ConfigRepository {
    let policy = match default_policy {
        AuthPolicy::Anonymous => "anonymous",
        AuthPolicy::Required => "required",
    };
    ConfigLoader::testing()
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
                "clock_skew_secs": 30,
                "reject_expiring_in_less_than_secs": 0,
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
        .load()
        .unwrap()
}

pub(super) async fn boot(repository: ConfigRepository) -> (Router, PluginManager) {
    let pipeline = Arc::new(Mutex::new(None));
    let mut manager = PluginManager::new();
    manager.provide_framework_state(repository).unwrap();
    manager.register(SealPipeline(pipeline.clone())).unwrap();
    manager.register(AuthPlugin::new()).unwrap();
    manager.boot().await.unwrap();
    let sealed = pipeline.lock().unwrap().take().unwrap();
    let routes = Router::new()
        .route("/private", get(who))
        .route("/private/login", get(who));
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
    let mut header = Header::new(algorithm);
    header.kid = kid.map(str::to_owned);
    encode(
        &header,
        &Claims {
            sub: "alice",
            tenant: "tenant-a",
            role: "admin",
            iss: issuer,
            aud: audience,
            exp: jsonwebtoken::get_current_timestamp() + 600,
        },
        &EncodingKey::from_secret(key),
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

async fn context(mut request: Request, next: Next) -> Response {
    let context = RequestContext::new("test", AppState::default());
    if request.headers().contains_key("x-existing-identity") {
        context
            .set_identity(Arc::new(Identity::new("session-user", "session").unwrap()))
            .unwrap();
    }
    request.extensions_mut().insert(context);
    next.run(request).await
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
