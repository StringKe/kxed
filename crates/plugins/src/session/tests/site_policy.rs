//! `SitePolicy` 无状态跳过与 `SiteCsrfPolicy::SynchronizerToken` 同步器令牌强校验测试。

use super::support::{body, counter};
use crate::session::{
    csrf_token, LoadedRecord, MemorySessionStore, Session, SessionBackend, SessionKey,
    SessionPlugin, StoredRecord, CSRF_HEADER,
};
use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::header::{COOKIE, SET_COOKIE};
use axum::http::{Method, StatusCode};
use axum::routing::{get, post};
use axum::Router;
use kxed_core::testing::PluginHarness;
use kxed_web_site::{SiteCsrfPolicy, SitePolicy};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use tower::ServiceExt;
use tower_sessions::session_store;

#[derive(Clone, Debug)]
struct CountingBackend {
    inner: MemorySessionStore,
    ops: Arc<AtomicUsize>,
}

impl CountingBackend {
    fn new() -> Self {
        Self {
            inner: MemorySessionStore::new(32, 32),
            ops: Arc::new(AtomicUsize::new(0)),
        }
    }

    fn count(&self) -> usize {
        self.ops.load(Ordering::SeqCst)
    }
}

impl SessionBackend for CountingBackend {
    async fn create(&self, key: SessionKey, record: &StoredRecord) -> session_store::Result<bool> {
        self.ops.fetch_add(1, Ordering::SeqCst);
        self.inner.create(key, record).await
    }

    async fn save(&self, key: SessionKey, record: &StoredRecord) -> session_store::Result<()> {
        self.ops.fetch_add(1, Ordering::SeqCst);
        self.inner.save(key, record).await
    }

    async fn load(&self, key: SessionKey, max_bytes: usize) -> session_store::Result<LoadedRecord> {
        self.ops.fetch_add(1, Ordering::SeqCst);
        self.inner.load(key, max_bytes).await
    }

    async fn delete(&self, key: SessionKey) -> session_store::Result<()> {
        self.ops.fetch_add(1, Ordering::SeqCst);
        self.inner.delete(key).await
    }
}

async fn inspect_extensions(request: Request) -> String {
    let has_tower_session = request
        .extensions()
        .get::<tower_sessions::Session>()
        .is_some();
    let has_kxed_session = Session::from_extensions(request.extensions()).is_ok();
    format!("{has_tower_session}:{has_kxed_session}")
}

async fn csrf_issue(session: Session) -> String {
    csrf_token(&session).await.unwrap()
}

async fn mutate(State(hit): State<Arc<AtomicBool>>) -> &'static str {
    hit.store(true, Ordering::SeqCst);
    "mutated"
}

fn with_policy(mut request: Request, policy: SitePolicy) -> Request {
    request.extensions_mut().insert(Arc::new(policy));
    request
}

#[tokio::test]
async fn stateless_site_policy_skips_session_and_emits_no_cookie() {
    let backend = CountingBackend::new();
    let router = Router::new()
        .route("/count", get(counter))
        .route("/inspect", get(inspect_extensions));
    let mut running = PluginHarness::new()
        .config_override("session.always_save", true)
        .plugin(SessionPlugin::backend(backend.clone()))
        .boot_http(router, None)
        .await
        .unwrap();
    let router = running.http().unwrap();

    let seeded = router
        .clone()
        .oneshot(Request::get("/count").body(Body::empty()).unwrap())
        .await
        .unwrap();
    let cookie = seeded.headers()[SET_COOKIE]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_owned();
    let ops_before = backend.count();
    assert!(ops_before > 0);

    let inspect = with_policy(
        Request::get("/inspect")
            .header(COOKIE, &cookie)
            .body(Body::empty())
            .unwrap(),
        SitePolicy::new().with_stateless_session(),
    );
    let response = router.clone().oneshot(inspect).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert!(response.headers().get(SET_COOKIE).is_none());
    assert_eq!(body(response.into_body()).await, "false:false");
    assert_eq!(backend.count(), ops_before);

    let touch = with_policy(
        Request::get("/count")
            .header(COOKIE, &cookie)
            .body(Body::empty())
            .unwrap(),
        SitePolicy::new().with_stateless_session(),
    );
    let response = router.oneshot(touch).await.unwrap();
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert!(response.headers().get(SET_COOKIE).is_none());
    assert_eq!(backend.count(), ops_before);
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn synchronizer_token_policy_enforces_csrf_on_unsafe_methods() {
    let hit = Arc::new(AtomicBool::new(false));
    let router = Router::new()
        .route("/token", get(csrf_issue))
        .route("/mutate", post(mutate))
        .with_state(Arc::clone(&hit));
    let mut running = PluginHarness::new()
        .plugin(SessionPlugin::new())
        .boot_http(router, None)
        .await
        .unwrap();
    let router = running.http().unwrap();
    let policy = SitePolicy::new().with_csrf(SiteCsrfPolicy::SynchronizerToken);

    let issued = router
        .clone()
        .oneshot(with_policy(
            Request::get("/token").body(Body::empty()).unwrap(),
            policy.clone(),
        ))
        .await
        .unwrap();
    assert_eq!(issued.status(), StatusCode::OK);
    let cookie = issued.headers()[SET_COOKIE]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_owned();
    let token = body(issued.into_body()).await;
    assert_eq!(token.len(), 64);

    let mut wrong = token.clone().into_bytes();
    wrong[0] = if wrong[0] == b'0' { b'1' } else { b'0' };
    let wrong = String::from_utf8(wrong).unwrap();

    for headers in [
        Vec::new(),
        vec![wrong.as_str()],
        vec![token.as_str(), token.as_str()],
    ] {
        let mut builder = Request::builder()
            .method(Method::POST)
            .uri("/mutate")
            .header(COOKIE, &cookie);
        for value in headers {
            builder = builder.header(CSRF_HEADER, value);
        }
        let response = router
            .clone()
            .oneshot(with_policy(
                builder.body(Body::empty()).unwrap(),
                policy.clone(),
            ))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
        let payload: serde_json::Value =
            serde_json::from_str(&body(response.into_body()).await).unwrap();
        assert_eq!(payload["error"], "csrf_token_mismatch", "{payload}");
        assert!(!hit.load(Ordering::SeqCst));
    }

    let accepted = router
        .oneshot(with_policy(
            Request::post("/mutate")
                .header(COOKIE, &cookie)
                .header(CSRF_HEADER, &token)
                .body(Body::empty())
                .unwrap(),
            policy,
        ))
        .await
        .unwrap();
    assert_eq!(accepted.status(), StatusCode::OK);
    assert_eq!(body(accepted.into_body()).await, "mutated");
    assert!(hit.load(Ordering::SeqCst));
    running.shutdown().await.unwrap();
}
