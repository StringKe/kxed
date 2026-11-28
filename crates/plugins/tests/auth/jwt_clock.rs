//! `TestClock` 是进程级的：前移时钟的用例单独成一个测试二进制，`cargo test` 下不改动同进程其他用例读到的时间。

use axum::body::Body;
use axum::extract::Request;
use axum::http::header::AUTHORIZATION;
use axum::http::StatusCode;
use axum::middleware::Next;
use axum::response::Response;
use axum::routing::get;
use axum::Router;
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use kxed_core::plugin::{
    AppState, Plugin, PluginDeclaration, PluginManager, PluginResult, PluginRun, PublicHttpGraphs,
    SealedHttpPipeline,
};
use kxed_core::testing::TestClock;
use kxed_core::{ConfigLoader, ProcessTopology, RequestContext};
use kxed_plugins::auth::jsonwebtoken::{
    encode, get_current_timestamp, Algorithm, EncodingKey, Header,
};
use kxed_plugins::auth::AuthPlugin;
use serde::Serialize;
use serde_json::json;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tower::ServiceExt;

const KEY: &[u8; 64] = b"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

struct SealPipeline(Arc<Mutex<Option<SealedHttpPipeline>>>);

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
    role: &'a str,
    iss: &'a str,
    aud: &'a str,
    exp: u64,
}

async fn boot() -> (Router, PluginManager) {
    let repository = ConfigLoader::testing()
        .with_override("audit.actor_id_type", "varchar")
        .unwrap()
        .with_override("auth.default_policy", "required")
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
                "require_type": true,
                "metadata_claims": [{"name": "role", "claim": "role", "required": true}],
                "keys": [{
                    "kid": "main",
                    "algorithm": "HS256",
                    "material": {"format": "hmac_base64", "value": STANDARD.encode(KEY)}
                }]
            }),
        )
        .unwrap()
        .load()
        .unwrap();
    let pipeline = Arc::new(Mutex::new(None));
    let mut manager = PluginManager::new();
    manager.provide_framework_state(repository).unwrap();
    manager
        .provide_framework_state(ProcessTopology::single_process())
        .unwrap();
    manager.register(SealPipeline(pipeline.clone())).unwrap();
    manager.register(AuthPlugin::new()).unwrap();
    manager.boot().await.unwrap();
    let sealed = pipeline.lock().unwrap().take().unwrap();
    let routes = Router::new().route("/private", get(|| async { "ok" }));
    let (router, _) = sealed
        .apply(PublicHttpGraphs::new(routes, None))
        .into_parts();
    (router.layer(axum::middleware::from_fn(context)), manager)
}

async fn context(mut request: Request, next: Next) -> Response {
    request
        .extensions_mut()
        .insert(RequestContext::new("test", AppState::default()));
    next.run(request).await
}

fn token() -> String {
    let mut header = Header::new(Algorithm::HS256);
    header.kid = Some("main".to_owned());
    let claims = Claims {
        sub: "alice",
        role: "admin",
        iss: "https://issuer.example",
        aud: "kxed-api",
        exp: get_current_timestamp() + 600,
    };
    encode(&header, &claims, &EncodingKey::from_secret(KEY).unwrap()).unwrap()
}

/// jsonwebtoken 读系统时钟；应用时钟前移过 exp 加容忍窗口后 JWT 被拒，前移不到时仍接受，回到系统时钟后恢复。
#[tokio::test]
async fn a_jwt_expires_when_the_app_clock_travels_past_its_accepted_window() {
    let (router, mut manager) = boot().await;
    let token = token();
    let clock = TestClock::new();
    let mut statuses = Vec::new();
    for travel in [Some(300), Some(400), None] {
        match travel {
            Some(seconds) => clock.travel(Duration::from_secs(seconds)),
            None => clock.travel_back(),
        }
        let request = Request::builder()
            .uri("/private")
            .header(AUTHORIZATION, format!("Bearer {token}"))
            .body(Body::empty())
            .unwrap();
        statuses.push(router.clone().oneshot(request).await.unwrap().status());
    }
    manager.shutdown().await.unwrap();
    assert_eq!(
        statuses,
        [StatusCode::OK, StatusCode::UNAUTHORIZED, StatusCode::OK]
    );
}
