use crate::{
    AuthConfig, AuthError, AuthFuture, AuthPlugin, AuthPrincipal, AuthSessionValidator,
    AuthSessions, LoginOptions, MemoryAuthStore, StoredAuthSession,
};
use axum::{
    body::Body,
    http::{Request, StatusCode},
    routing::get,
    Router,
};
use kxed_core::{testing::PluginHarness, ConfigLoader, ExposeSecret, RequestContext};
use std::{sync::Arc, time::Duration};
use tower::ServiceExt;

#[tokio::test]
async fn middleware_accepts_tokens_and_rejects_them_after_revocation() {
    let mut running = PluginHarness::new()
        .config_override("auth.required_paths", ["/private"])
        .plugin(AuthPlugin::new().with_store(Arc::new(MemoryAuthStore::new(16).unwrap())))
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

#[cfg(feature = "session")]
#[tokio::test]
async fn cookie_and_bearer_credentials_cannot_choose_different_identities() {
    use kxed_plugin_session::{Session, SessionPlugin};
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
    let mut running = PluginHarness::new()
        .plugin(SessionPlugin::new())
        .plugin(
            AuthPlugin::new()
                .with_store(Arc::new(MemoryAuthStore::new(16).unwrap()))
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

#[cfg(feature = "session")]
#[tokio::test]
async fn session_authentication_requires_both_a_store_and_session_provider() {
    use kxed_plugin_session::SessionPlugin;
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
    let config = repository.section::<AuthConfig>().unwrap();
    assert_eq!(config.stateful.max_sessions_per_subject, 2);
    assert_eq!(config.stateful.token_lifetime_seconds, 2_592_000);
    for (field, value) in [
        ("session_lifetime_seconds", 0),
        ("session_idle_seconds", 86_401),
        ("max_sessions_per_subject", 1_025),
        ("operation_timeout_seconds", 61),
        ("cleanup_batch_size", 0),
    ] {
        let repository = ConfigLoader::testing()
            .with_override(&format!("auth.stateful.{field}"), value)
            .unwrap()
            .load()
            .unwrap();
        assert!(repository.section::<AuthConfig>().is_err());
    }
    let secret = "confidential-invalid-setting";
    let repository = ConfigLoader::testing()
        .with_override("auth.stateful.max_sessions_per_subject", secret)
        .unwrap()
        .load()
        .unwrap();
    let error = repository
        .section::<AuthConfig>()
        .err()
        .unwrap()
        .to_string();
    assert!(!error.contains(secret));
}

struct SlowValidator;

impl AuthSessionValidator for SlowValidator {
    fn valid<'a>(&'a self, _: &'a StoredAuthSession) -> AuthFuture<'a, bool> {
        Box::pin(async {
            tokio::time::sleep(Duration::from_secs(60)).await;
            Ok(true)
        })
    }
}

#[tokio::test]
async fn account_validator_timeouts_fail_closed() {
    let config = crate::StatefulAuthConfig {
        operation_timeout_seconds: 1,
        ..crate::StatefulAuthConfig::default()
    };
    let auth = AuthSessions::new(Arc::new(MemoryAuthStore::new(16).unwrap()), config)
        .unwrap()
        .with_validator(Arc::new(SlowValidator));
    let result = tokio::time::timeout(
        Duration::from_secs(3),
        auth.issue_token(AuthPrincipal::new("alice"), LoginOptions::default()),
    )
    .await
    .unwrap();
    assert_eq!(result.err(), Some(AuthError::Unavailable));
}
