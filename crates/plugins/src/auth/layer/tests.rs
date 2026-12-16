use super::{AuthLayer, AuthRuntime};
use crate::auth::jsonwebtoken::{encode, Algorithm, EncodingKey, Header};
use crate::auth::{AuthConfig, AuthGuards, AuthMetrics, AuthPlugin};
use axum::body::Body;
use axum::http::header::AUTHORIZATION;
use axum::http::{Request, StatusCode};
use axum::routing::get;
use axum::Router;
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use http_body_util::BodyExt;
use kxed_core::audit::ActorIdKind;
use kxed_core::plugin::AppState;
use kxed_core::testing::{PluginHarness, RunningPluginHarness};
use kxed_core::RequestContext;
use kxed_web_site::SitePolicy;
use serde_json::json;
use std::sync::Arc;
use tower::ServiceExt;

const JWT_KEY: &[u8; 64] = b"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

fn base_harness() -> PluginHarness {
    PluginHarness::new()
        .config_override("audit.actor_id_type", "varchar")
        .config_override("auth.default_policy", "required")
        .config_override("auth.anonymous_paths", json!(["/public"]))
        .config_override(
            "auth.jwt",
            json!({
                "enabled": true,
                "guard": "user",
                "issuers": ["https://issuer.example"],
                "audiences": ["kxed-api"],
                "clock_skew": "30s",
                "reject_expiring_in_less_than": "0s",
                "require_expiration": true,
                "validate_not_before": true,
                "require_not_before": false,
                "require_type": true,
                "keys": [{
                    "kid": "main",
                    "algorithm": "HS256",
                    "material": {
                        "format": "hmac_base64",
                        "value": STANDARD.encode(JWT_KEY)
                    }
                }]
            }),
        )
}

fn bearer_jwt(subject: &str) -> String {
    let mut header = Header::new(Algorithm::HS256);
    header.kid = Some("main".to_owned());
    let exp = crate::auth::jsonwebtoken::get_current_timestamp() + 600;
    let claims = json!({
        "sub": subject,
        "iss": "https://issuer.example",
        "aud": "kxed-api",
        "exp": exp,
    });
    encode(
        &header,
        &claims,
        &EncodingKey::from_secret(JWT_KEY).unwrap(),
    )
    .unwrap()
}

fn layer_router(running: &RunningPluginHarness) -> Router {
    let config = running.config::<AuthConfig>().unwrap();
    let guards = running.state::<AuthGuards>().unwrap();
    let runtime = AuthRuntime::compile(
        &config,
        guards,
        running.state::<AuthMetrics>().unwrap(),
        ActorIdKind::Varchar(64),
        Arc::new(super::StatelessCookieFallback::default()),
    )
    .unwrap();
    Router::new()
        .route("/private", get(who))
        .route("/public", get(who))
        .layer(AuthLayer(runtime))
}

async fn who(context: RequestContext) -> String {
    context
        .identity()
        .map_or_else(|| "anonymous".to_owned(), |id| id.subject().to_owned())
}

async fn send(router: &Router, request: Request<Body>) -> (StatusCode, String) {
    let response = router.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (status, String::from_utf8(bytes.to_vec()).unwrap())
}

fn build_request(path: &str, token: Option<&str>, stateless: bool) -> Request<Body> {
    let mut builder = Request::builder().uri(path);
    if let Some(token) = token {
        builder = builder.header(AUTHORIZATION, format!("Bearer {token}"));
    }
    let mut request = builder.body(Body::empty()).unwrap();
    request
        .extensions_mut()
        .insert(RequestContext::new("test", AppState::default()));
    if stateless {
        request
            .extensions_mut()
            .insert(Arc::new(SitePolicy::new().with_stateless_session()));
    }
    request
}

#[tokio::test]
async fn stateless_policy_keeps_bearer_jwt_authentication_working() {
    let mut running = base_harness()
        .plugin(AuthPlugin::new())
        .boot()
        .await
        .unwrap();
    let router = layer_router(&running);

    let token = bearer_jwt("jwt-alice");
    assert_eq!(
        send(&router, build_request("/private", Some(&token), true)).await,
        (StatusCode::OK, "jwt-alice".to_owned())
    );
    assert_eq!(
        send(&router, build_request("/private", None, true)).await.0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        send(&router, build_request("/public", None, true)).await,
        (StatusCode::OK, "anonymous".to_owned())
    );
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn site_auth_policy_controls_required_anonymous_and_passthrough_per_request() {
    use kxed_web_site::SiteAuthPolicy;

    let mut running = base_harness()
        .plugin(AuthPlugin::new())
        .boot()
        .await
        .unwrap();
    let config = running.config::<AuthConfig>().unwrap();
    let guards = running.state::<AuthGuards>().unwrap();
    let runtime = AuthRuntime::compile(
        &config,
        guards,
        running.state::<AuthMetrics>().unwrap(),
        ActorIdKind::Varchar(64),
        Arc::new(super::StatelessCookieFallback::default()),
    )
    .unwrap();
    let router = Router::new()
        .route(
            "/private",
            get(
                |context: RequestContext, headers: axum::http::HeaderMap| async move {
                    let who = context
                        .identity()
                        .map_or_else(|| "anonymous".to_owned(), |id| id.subject().to_owned());
                    let raw_auth = headers
                        .get(AUTHORIZATION)
                        .and_then(|v| v.to_str().ok())
                        .unwrap_or("none");
                    format!("{who}|{raw_auth}")
                },
            ),
        )
        .route("/public", get(who))
        .layer(AuthLayer(runtime));

    let with_site_auth = |path: &str, auth_header: Option<&str>, site_auth: SiteAuthPolicy| {
        let mut builder = Request::builder().uri(path);
        if let Some(value) = auth_header {
            builder = builder.header(AUTHORIZATION, value);
        }
        let mut request = builder.body(Body::empty()).unwrap();
        request
            .extensions_mut()
            .insert(RequestContext::new("test", AppState::default()));
        request
            .extensions_mut()
            .insert(Arc::new(SitePolicy::new().with_auth(site_auth)));
        request
    };

    // Passthrough 跳过全部凭据校验并原样保留自定义 Authorization 头。
    assert_eq!(
        send(
            &router,
            with_site_auth(
                "/private",
                Some("Bearer custom-tus-token"),
                SiteAuthPolicy::Passthrough
            )
        )
        .await,
        (
            StatusCode::OK,
            "anonymous|Bearer custom-tus-token".to_owned()
        )
    );
    // Anonymous 放行无凭据访问，同时仍对携带的合法 JWT 解析身份、对非法 Bearer 拒绝。
    assert_eq!(
        send(
            &router,
            with_site_auth("/private", None, SiteAuthPolicy::Anonymous)
        )
        .await,
        (StatusCode::OK, "anonymous|none".to_owned())
    );
    let token = bearer_jwt("jwt-alice");
    assert_eq!(
        send(
            &router,
            with_site_auth(
                "/private",
                Some(&format!("Bearer {token}")),
                SiteAuthPolicy::Anonymous
            )
        )
        .await,
        (StatusCode::OK, format!("jwt-alice|Bearer {token}"))
    );
    assert_eq!(
        send(
            &router,
            with_site_auth(
                "/private",
                Some("Bearer invalid.jwt.token"),
                SiteAuthPolicy::Anonymous
            )
        )
        .await
        .0,
        StatusCode::UNAUTHORIZED
    );
    // Required 覆盖全局 anonymous_paths（/public），无凭据一律拒绝 401。
    assert_eq!(
        send(
            &router,
            with_site_auth("/public", None, SiteAuthPolicy::Required)
        )
        .await
        .0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        send(
            &router,
            with_site_auth(
                "/public",
                Some(&format!("Bearer {token}")),
                SiteAuthPolicy::Required
            )
        )
        .await,
        (StatusCode::OK, "jwt-alice".to_owned())
    );

    running.shutdown().await.unwrap();
}

#[cfg(feature = "auth-session")]
mod session_tests {
    use super::*;
    use crate::auth::{
        AuthError, AuthPrincipal, AuthSessionValidator, AuthSessions, LoginOptions,
        MemoryAuthStore, RevokeScope, StoredAuthSession,
    };
    use crate::session::tower_sessions::session_store;
    use crate::session::{
        LoadedRecord, MemorySessionStore, Session, SessionBackend, SessionKey, SessionPlugin,
        SessionRecords, StoredRecord,
    };
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct AcceptAll;

    impl AuthSessionValidator for AcceptAll {
        async fn is_valid(&self, _: &StoredAuthSession) -> Result<bool, AuthError> {
            Ok(true)
        }
    }

    #[derive(Clone, Debug)]
    struct CountingBackend {
        inner: MemorySessionStore,
        loads: Arc<AtomicUsize>,
        saves: Arc<AtomicUsize>,
    }

    impl CountingBackend {
        fn new() -> Self {
            Self {
                inner: MemorySessionStore::new(16, 16),
                loads: Arc::default(),
                saves: Arc::default(),
            }
        }

        fn reset(&self) {
            self.loads.store(0, Ordering::SeqCst);
            self.saves.store(0, Ordering::SeqCst);
        }

        fn loads(&self) -> usize {
            self.loads.load(Ordering::SeqCst)
        }

        fn saves(&self) -> usize {
            self.saves.load(Ordering::SeqCst)
        }
    }

    impl SessionBackend for CountingBackend {
        async fn create(
            &self,
            key: SessionKey,
            record: &StoredRecord,
        ) -> session_store::Result<bool> {
            self.saves.fetch_add(1, Ordering::SeqCst);
            self.inner.create(key, record).await
        }

        async fn save(&self, key: SessionKey, record: &StoredRecord) -> session_store::Result<()> {
            self.saves.fetch_add(1, Ordering::SeqCst);
            self.inner.save(key, record).await
        }

        async fn load(
            &self,
            key: SessionKey,
            max_bytes: usize,
        ) -> session_store::Result<LoadedRecord> {
            self.loads.fetch_add(1, Ordering::SeqCst);
            self.inner.load(key, max_bytes).await
        }

        async fn delete(&self, key: SessionKey) -> session_store::Result<()> {
            self.inner.delete(key).await
        }
    }

    async fn boot_cookie_and_jwt(cookies: &CountingBackend) -> RunningPluginHarness {
        base_harness()
            .plugin(SessionPlugin::backend(cookies.clone()))
            .plugin(
                AuthPlugin::new()
                    .with_store(MemoryAuthStore::new(16).unwrap(), AcceptAll)
                    .with_sessions(),
            )
            .boot()
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn stateless_skips_cookie_guard_and_allows_bearer_without_session_layer() {
        let cookies = CountingBackend::new();
        let mut running = boot_cookie_and_jwt(&cookies).await;
        let router = layer_router(&running);

        assert_eq!(
            send(&router, build_request("/private", None, false))
                .await
                .0,
            StatusCode::SERVICE_UNAVAILABLE
        );
        assert_eq!(
            send(&router, build_request("/public", None, true)).await,
            (StatusCode::OK, "anonymous".to_owned())
        );
        assert_eq!(
            send(&router, build_request("/private", None, true)).await.0,
            StatusCode::UNAUTHORIZED
        );
        let token = bearer_jwt("jwt-alice");
        assert_eq!(
            send(&router, build_request("/private", Some(&token), true)).await,
            (StatusCode::OK, "jwt-alice".to_owned())
        );
        running.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn stateless_does_not_read_or_unbind_cookie_session_even_when_present() {
        let cookies = CountingBackend::new();
        let mut running = boot_cookie_and_jwt(&cookies).await;
        let router = layer_router(&running);
        let auth = running.state::<AuthSessions>().unwrap();

        let store = Arc::new(SessionRecords::new(cookies.clone()));
        let login_session = Session::new(None, Arc::clone(&store), None);
        auth.login(
            &login_session,
            AuthPrincipal::new("cookie-bob"),
            LoginOptions::default(),
        )
        .await
        .unwrap();
        let session_id = login_session.id();

        let with_session = |path: &str, token: Option<&str>, stateless: bool| {
            let mut request = build_request(path, token, stateless);
            let fresh = Session::new(session_id, Arc::clone(&store), None);
            request.extensions_mut().insert(fresh.inner().clone());
            request
        };

        cookies.reset();
        assert_eq!(
            send(&router, with_session("/private", None, true)).await.0,
            StatusCode::UNAUTHORIZED
        );
        assert_eq!((cookies.loads(), cookies.saves()), (0, 0));

        let token = bearer_jwt("jwt-alice");
        assert_eq!(
            send(&router, with_session("/private", Some(&token), true)).await,
            (StatusCode::OK, "jwt-alice".to_owned())
        );
        assert_eq!((cookies.loads(), cookies.saves()), (0, 0));

        assert_eq!(
            send(&router, with_session("/private", None, false)).await,
            (StatusCode::OK, "cookie-bob".to_owned())
        );
        assert!(cookies.loads() > 0);

        auth.revoke("cookie-bob", RevokeScope::All).await.unwrap();
        cookies.reset();
        assert_eq!(
            send(&router, with_session("/public", None, true)).await,
            (StatusCode::OK, "anonymous".to_owned())
        );
        assert_eq!((cookies.loads(), cookies.saves()), (0, 0));

        // 对照：默认策略下失效登录记录会读取会话并触发 unbind 写回。
        assert_eq!(
            send(&router, with_session("/public", None, false)).await,
            (StatusCode::OK, "anonymous".to_owned())
        );
        assert!(cookies.loads() > 0);
        assert!(cookies.saves() > 0);

        running.shutdown().await.unwrap();
    }
}
