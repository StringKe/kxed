use crate::{AuthConfig, AuthPlugin, AuthPrincipal, AuthSessions, LoginOptions, MemoryAuthStore};
use axum::{
    body::Body,
    http::{Request, StatusCode},
    routing::get,
    Router,
};
use kxed_core::access::{AccessError, AccessFuture, Grants, GuardAccess, GuardAccessRegistry};
use kxed_core::{AppCtx, ConfigLoader, ExposeSecret, RequestContext};
use serde_json::json;
use std::{sync::Arc, time::Duration};
use tower::ServiceExt;

#[tokio::test]
async fn middleware_accepts_tokens_and_rejects_them_after_revocation() {
    let mut running = super::harness()
        .config_override("auth.required_paths", ["/private"])
        .plugin(AuthPlugin::new().with_store(
            Arc::new(MemoryAuthStore::new(16).unwrap()),
            super::accepting(),
        ))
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
    let mut running = super::harness()
        .plugin(SessionPlugin::new())
        .plugin(
            AuthPlugin::new()
                .with_store(
                    Arc::new(MemoryAuthStore::new(16).unwrap()),
                    super::accepting(),
                )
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
    use kxed_core::testing::PluginHarness;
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
    assert_eq!(config.stateful.token_lifetime, Duration::from_secs(604_800));
    assert!(config.default_policy == crate::AuthPolicy::Required);
    for (key, value) in [
        ("stateful.session_lifetime", json!("0s")),
        ("stateful.session_idle", json!("24h 1s")),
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
        let Err(error) = repository.section::<AuthConfig>() else {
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
    let config = repository.section::<AuthConfig>().unwrap();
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
    let error = repository
        .section::<AuthConfig>()
        .err()
        .unwrap()
        .to_string();
    assert!(!error.contains(secret));
}

struct Reports;

impl GuardAccess for Reports {
    fn grants<'a>(&'a self, identity: &'a kxed_core::Identity) -> AccessFuture<'a> {
        let permissions = match identity.subject() {
            "alice" => vec!["report.*"],
            "hang" => return Box::pin(std::future::pending::<Result<Grants, AccessError>>()),
            _ => Vec::new(),
        };
        Box::pin(async move { Ok(Grants::new(Vec::<&str>::new(), permissions).unwrap()) })
    }
}

fn report_route() -> Router {
    Router::new().route(
        "/report",
        get(
            |ctx: AppCtx| async move { ctx.require_permission("report.view").await.map(|()| "ok") },
        ),
    )
}

#[tokio::test]
async fn hanging_guard_access_fails_handler_checks_within_operation_timeout() {
    let mut running = super::harness()
        .config_override("auth.stateful.operation_timeout", "1s")
        .plugin(
            AuthPlugin::new()
                .with_store(
                    Arc::new(MemoryAuthStore::new(16).unwrap()),
                    super::accepting(),
                )
                .with_access(Arc::new(Reports)),
        )
        .boot_http(report_route(), None)
        .await
        .unwrap();
    let auth = running.state::<AuthSessions>().unwrap();
    let issued = auth
        .issue_token(AuthPrincipal::new("hang"), LoginOptions::default())
        .await
        .unwrap();
    let request = Request::builder()
        .uri("/report")
        .header(
            "Authorization",
            format!("Bearer {}", issued.token.expose_secret()),
        )
        .body(Body::empty())
        .unwrap();
    let response = tokio::time::timeout(
        kxed_core::testing::EVENT_LIMIT,
        running.http().unwrap().oneshot(request),
    )
    .await
    .expect("handler permission check must not wait on a hanging GuardAccess")
    .unwrap();
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn guard_access_supplies_grants_to_handler_permission_checks() {
    let mut running = super::harness()
        .plugin(
            AuthPlugin::new()
                .with_store(
                    Arc::new(MemoryAuthStore::new(16).unwrap()),
                    super::accepting(),
                )
                .with_access(Arc::new(Reports)),
        )
        .boot_http(report_route(), None)
        .await
        .unwrap();
    assert!(running
        .state::<GuardAccessRegistry>()
        .unwrap()
        .contains("user"));
    let auth = running.state::<AuthSessions>().unwrap();
    let router = running.http().unwrap();
    let mut statuses = Vec::new();
    // 默认空 abilities 的 token 没有任何权限，`*` 等同账户权限。
    for (subject, abilities) in [
        (Some("alice"), vec!["*"]),
        (Some("bob"), vec!["*"]),
        (Some("alice"), Vec::new()),
        (None, Vec::new()),
    ] {
        let mut request = Request::builder().uri("/report");
        if let Some(subject) = subject {
            let options = LoginOptions {
                abilities: abilities.into_iter().map(String::from).collect(),
                ..LoginOptions::default()
            };
            let issued = auth
                .issue_token(AuthPrincipal::new(subject), options)
                .await
                .unwrap();
            let bearer = format!("Bearer {}", issued.token.expose_secret());
            request = request.header("Authorization", bearer);
        }
        let request = request.body(Body::empty()).unwrap();
        statuses.push(router.clone().oneshot(request).await.unwrap().status());
    }
    assert_eq!(
        statuses,
        [
            StatusCode::OK,
            StatusCode::FORBIDDEN,
            StatusCode::FORBIDDEN,
            StatusCode::UNAUTHORIZED
        ]
    );
    running.shutdown().await.unwrap();
}
