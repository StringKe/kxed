use crate::auth::{
    AuthConfig, AuthPlugin, AuthPrincipal, AuthSessions, LoginOptions, MemoryAuthStore,
};
use axum::{
    body::Body,
    http::{Request, StatusCode},
    routing::get,
    Router,
};
use kxed_core::{ConfigLoader, ExposeSecret, RequestContext};
use serde_json::json;
use std::time::Duration;
use tower::ServiceExt;

#[tokio::test]
async fn middleware_accepts_tokens_and_rejects_them_after_revocation() {
    let mut running = super::harness()
        .config_override("auth.required_paths", ["/private"])
        .plugin(AuthPlugin::new().with_store(MemoryAuthStore::new(16).unwrap(), super::accepting()))
        .boot_http(
            Router::new().route(
                "/private",
                get(|context: RequestContext| async move {
                    context.identity().unwrap().subject().to_string()
                }),
            ),
            None,
        )
        .await
        .unwrap();
    let auth = running.state::<AuthSessions>().unwrap();
    let token = auth
        .issue_token(AuthPrincipal::new("alice"), LoginOptions::default())
        .await
        .unwrap();
    let router = running.http().unwrap();
    let request = || {
        Request::builder()
            .uri("/private")
            .header(
                "Authorization",
                format!("Bearer {}", token.token.expose_secret()),
            )
            .body(Body::empty())
            .unwrap()
    };
    let response = router.clone().oneshot(request()).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        axum::body::to_bytes(response.into_body(), 1024)
            .await
            .unwrap(),
        "alice"
    );
    let identity = auth
        .authenticate_token(token.token.expose_secret())
        .await
        .unwrap();
    auth.revoke_current(&identity).await.unwrap();
    assert_eq!(
        router.oneshot(request()).await.unwrap().status(),
        StatusCode::UNAUTHORIZED
    );
    running.shutdown().await.unwrap();
    assert!(running.is_shutdown());
}

#[cfg(feature = "auth-session")]
#[tokio::test]
async fn cookie_and_bearer_credentials_cannot_choose_different_identities() {
    use crate::session::{Session, SessionPlugin};
    let routes = Router::new()
        .route(
            "/login",
            get(|context: RequestContext, session: Session| async move {
                let auth = context.state::<AuthSessions>().unwrap();
                auth.login(
                    &session,
                    AuthPrincipal::new("cookie-user"),
                    LoginOptions::default(),
                )
                .await
                .unwrap();
                "ok"
            }),
        )
        .route("/private", get(|| async { "private" }));
    let mut running = super::harness()
        .plugin(SessionPlugin::new())
        .plugin(
            AuthPlugin::new()
                .with_store(MemoryAuthStore::new(16).unwrap(), super::accepting())
                .with_sessions(),
        )
        .boot_http(routes, None)
        .await
        .unwrap();
    let router = running.http().unwrap();
    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .uri("/login")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let cookie = response.headers()["set-cookie"]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap();
    let token = running
        .state::<AuthSessions>()
        .unwrap()
        .issue_token(AuthPrincipal::new("token-user"), LoginOptions::default())
        .await
        .unwrap();
    let response = router
        .oneshot(
            Request::builder()
                .uri("/private")
                .header("Cookie", cookie)
                .header(
                    "Authorization",
                    format!("Bearer {}", token.token.expose_secret()),
                )
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    running.shutdown().await.unwrap();
}

#[cfg(feature = "auth-session")]
#[tokio::test]
async fn session_authentication_requires_both_a_store_and_session_provider() {
    use crate::session::SessionPlugin;
    use kxed_core::testing::PluginHarness;
    let missing = PluginHarness::new()
        .plugin(AuthPlugin::new().with_sessions())
        .boot()
        .await
        .err()
        .unwrap();
    assert!(missing.to_string().contains("SessionCapability"));
    let missing = PluginHarness::new()
        .plugin(SessionPlugin::new())
        .plugin(AuthPlugin::new().with_sessions())
        .boot()
        .await
        .err()
        .unwrap();
    assert!(missing.to_string().contains("AuthStore"));
}

#[test]
fn stateful_configuration_has_precedence_bounds_and_redacted_errors() {
    let repository = ConfigLoader::testing()
        .with_override("auth.stateful.max_sessions_per_subject", 10)
        .unwrap()
        .with_override("auth.stateful.max_sessions_per_subject", 2)
        .unwrap()
        .load()
        .unwrap();
    let config = repository.config::<AuthConfig>().unwrap();
    assert_eq!(config.stateful.max_sessions_per_subject, 2);
    assert_eq!(config.stateful.token_lifetime, Duration::from_secs(604_800));
    assert!(config.default_policy == crate::auth::AuthPolicy::Required);
    for (key, value) in [
        ("stateful.session_lifetime", json!("0s")),
        ("stateful.session_idle_timeout", json!("24h 1s")),
        ("stateful.session_lifetime", json!("1500ms")),
        ("stateful.max_sessions_per_subject", json!(1_025)),
        ("stateful.operation_timeout", json!("61s")),
        ("stateful.operation_timeout", json!(5)),
        ("stateful.cleanup_batch_size", json!(0)),
        ("stateful.token_lifetime_seconds", json!(3_600)),
        ("jwt.clock_skew", json!("301s")),
        ("jwt.clock_skew_secs", json!(30)),
        ("jwt.reject_expiring_in_less_than_secs", json!(0)),
    ] {
        let repository = ConfigLoader::testing()
            .with_override(&format!("auth.{key}"), value)
            .unwrap()
            .load()
            .unwrap();
        let Err(error) = repository.config::<AuthConfig>() else {
            panic!("{key} accepted");
        };
        let field = key.rsplit('.').next().unwrap();
        if field.ends_with("_seconds") || field.ends_with("_secs") {
            assert!(error.to_string().contains(field), "{key}: {error}");
        }
    }
    let repository = ConfigLoader::testing()
        .with_override("auth.stateful.operation_timeout", "1500ms")
        .unwrap()
        .load()
        .unwrap();
    let config = repository.config::<AuthConfig>().unwrap();
    assert_eq!(
        config.stateful.operation_timeout,
        Duration::from_millis(1_500)
    );
    let secret = "confidential-invalid-setting";
    let repository = ConfigLoader::testing()
        .with_override("auth.stateful.max_sessions_per_subject", secret)
        .unwrap()
        .load()
        .unwrap();
    let error = repository.config::<AuthConfig>().err().unwrap().to_string();
    assert!(!error.contains(secret));
}
