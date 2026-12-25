//! 回归测试：单次 `GET /account/profile` 请求内 `kxed_auth_records` 与 `kxed_session_records` 去重、
//! 写后缓存失效防脏读，以及 `mesh_accessible_apps` 并发授权与严格保序。

use super::service::Directory;
use super::support::Browser;
use crate::auth::{
    AuthAudit, AuthError, AuthPlugin, AuthPrincipal, AuthSessions, AuthStore, LoginOptions,
    LoginPolicy, MemoryAuthStore, RevokeScope, StoredAuthSession,
};
use crate::livecell::{FlyAccountPlugin, FlyAccounts, LivecellPlugin};
use crate::session::{
    LoadedRecord, MemorySessionStore, SessionBackend, SessionKey, SessionPlugin, SessionRecords,
    StoredRecord,
};
use kxed_core::auth::{
    Authorizer, AuthzDecision, AuthzError, AuthzRequest, DenyReason, FilterPlan, FilterRequest,
};
use kxed_core::http::StatusCode;
use kxed_core::testing::PluginHarness;
use kxed_livecell::fly::{AppLink, Panel, PanelAccess};
use kxed_livecell::{LiveComponent, RenderCtx, RenderSsr, Viewer};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use tokio::sync::Barrier;
use tower_sessions_core::session_store;

#[derive(Clone)]
struct CountingAuthStore {
    inner: Arc<MemoryAuthStore>,
    loads: Arc<AtomicUsize>,
}

impl CountingAuthStore {
    fn new() -> Self {
        Self {
            inner: Arc::new(MemoryAuthStore::new(256).unwrap()),
            loads: Arc::default(),
        }
    }
    fn reset(&self) {
        self.loads.store(0, Ordering::SeqCst);
    }
    fn loads(&self) -> usize {
        self.loads.load(Ordering::SeqCst)
    }
}

impl AuthStore for CountingAuthStore {
    async fn health(&self) -> Result<(), AuthError> {
        self.inner.health().await
    }
    async fn issue(
        &self,
        session: StoredAuthSession,
        policy: LoginPolicy,
        limit: usize,
        audit: &AuthAudit,
    ) -> Result<(), AuthError> {
        self.inner.issue(session, policy, limit, audit).await
    }
    async fn replace(
        &self,
        current: &str,
        session: StoredAuthSession,
        audit: &AuthAudit,
    ) -> Result<bool, AuthError> {
        self.inner.replace(current, session, audit).await
    }
    async fn rebind(&self, id: &str, from: &str, to: &str, now: i64) -> Result<bool, AuthError> {
        self.inner.rebind(id, from, to, now).await
    }
    async fn load(
        &self,
        id: &str,
        now: i64,
        touch: bool,
    ) -> Result<Option<StoredAuthSession>, AuthError> {
        self.loads.fetch_add(1, Ordering::SeqCst);
        self.inner.load(id, now, touch).await
    }
    async fn list(&self, subject: &str, now: i64) -> Result<Vec<StoredAuthSession>, AuthError> {
        self.inner.list(subject, now).await
    }
    async fn revoke(
        &self,
        subject: &str,
        scope: RevokeScope,
        audit: &AuthAudit,
    ) -> Result<u64, AuthError> {
        self.inner.revoke(subject, scope, audit).await
    }
    async fn prune(&self, now: i64, limit: usize) -> Result<u64, AuthError> {
        self.inner.prune(now, limit).await
    }
}

#[derive(Clone, Debug)]
struct CountingSessionBackend {
    inner: MemorySessionStore,
    loads: Arc<AtomicUsize>,
}

impl CountingSessionBackend {
    fn new() -> Self {
        Self {
            inner: MemorySessionStore::new(256, 256),
            loads: Arc::default(),
        }
    }
    fn reset(&self) {
        self.loads.store(0, Ordering::SeqCst);
    }
    fn loads(&self) -> usize {
        self.loads.load(Ordering::SeqCst)
    }
}

impl SessionBackend for CountingSessionBackend {
    async fn create(&self, key: SessionKey, record: &StoredRecord) -> session_store::Result<bool> {
        self.inner.create(key, record).await
    }
    async fn save(&self, key: SessionKey, record: &StoredRecord) -> session_store::Result<()> {
        self.inner.save(key, record).await
    }
    async fn load(&self, key: SessionKey, max_bytes: usize) -> session_store::Result<LoadedRecord> {
        self.loads.fetch_add(1, Ordering::SeqCst);
        self.inner.load(key, max_bytes).await
    }
    async fn delete(&self, key: SessionKey) -> session_store::Result<()> {
        self.inner.delete(key).await
    }
}

struct DummyPage(&'static str);

impl LiveComponent for DummyPage {
    fn render(&self, _ctx: RenderCtx<'_>) -> impl RenderSsr {
        self.0
    }
}

struct BarrierAppAuthorizer {
    barrier: Arc<Barrier>,
    in_flight: Arc<AtomicUsize>,
    peak: Arc<AtomicUsize>,
    denied_slug: &'static str,
}

impl Authorizer for BarrierAppAuthorizer {
    fn inspect<'a>(
        &'a self,
        request: &'a AuthzRequest,
    ) -> Pin<Box<dyn Future<Output = Result<AuthzDecision, AuthzError>> + Send + 'a>> {
        let denied = request
            .resource
            .as_ref()
            .is_some_and(|r| r.id.as_ref() == format!("app:{}", self.denied_slug));
        Box::pin(async move {
            let active = self.in_flight.fetch_add(1, Ordering::SeqCst) + 1;
            self.peak.fetch_max(active, Ordering::SeqCst);
            self.barrier.wait().await;
            self.in_flight.fetch_sub(1, Ordering::SeqCst);
            Ok(if denied {
                AuthzDecision::deny(vec![], DenyReason::NoMatchingPermit, 0)
            } else {
                AuthzDecision::allow(vec![], 0)
            })
        })
    }

    fn plan_filter<'a>(
        &'a self,
        _request: &'a FilterRequest,
    ) -> Pin<Box<dyn Future<Output = Result<FilterPlan, AuthzError>> + Send + 'a>> {
        Box::pin(async { Ok(FilterPlan::DenyAll) })
    }
}

#[tokio::test]
async fn get_account_profile_deduplicates_auth_and_session_loads_within_request() {
    let auth_store = CountingAuthStore::new();
    let session_backend = CountingSessionBackend::new();
    let accounts = Arc::new(
        FlyAccounts::new(
            "/account",
            "/t/{tenant}/work",
            Arc::new(Directory::default()),
        )
        .unwrap()
        .with_accessible_apps([
            AppLink::new("Alpha", "/alpha").slug("alpha"),
            AppLink::new("Beta", "/beta").slug("beta"),
        ]),
    );
    let livecell = LivecellPlugin::new();
    Panel::new("admin", "/t/{tenant}", accounts.clone())
        .tenant_parameter("tenant")
        .page("work", "Workbench", || DummyPage("Work"))
        .page("reports", "Reports", || DummyPage("Reports"))
        .page("settings", "Settings", || DummyPage("Settings"))
        .register(&livecell.runtime())
        .unwrap();
    let mut running = PluginHarness::new()
        .config_override("audit.actor_id_type", "varchar")
        .config_override("auth.default_policy", "anonymous")
        .plugin(SessionPlugin::backend(session_backend.clone()))
        .plugin(
            AuthPlugin::new()
                .with_store(auth_store.clone(), accounts.clone())
                .with_sessions(),
        )
        .plugin(livecell)
        .plugin(FlyAccountPlugin::new(accounts.clone()))
        .boot_http(kxed_core::http::Router::new(), None)
        .await
        .unwrap();

    let mut browser = Browser {
        router: running.http().unwrap(),
        cookie: None,
    };
    let login = browser.get("/account/login").await;
    let signed_in = browser
        .post(
            "/account/login",
            &login.csrf(),
            &[("username", "alice"), ("password", "correct-password")],
        )
        .await;
    assert_eq!(signed_in.status, StatusCode::SEE_OTHER);

    let _warm = browser.get("/account/profile").await;
    auth_store.reset();
    session_backend.reset();

    let profile = browser.get("/account/profile").await;
    assert_eq!(profile.status, StatusCode::OK, "{}", profile.html);
    assert!(profile.html.contains("Alice"), "{}", profile.html);
    assert_eq!(auth_store.loads(), 2);
    assert_eq!(session_backend.loads(), 1);
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn request_cache_invalidates_immediately_after_logout_or_revocation() {
    let auth_store = CountingAuthStore::new();
    let session_backend = CountingSessionBackend::new();
    let accounts = Arc::new(
        FlyAccounts::new(
            "/account",
            "/t/{tenant}/work",
            Arc::new(Directory::default()),
        )
        .unwrap(),
    );
    let mut running = PluginHarness::new()
        .config_override("audit.actor_id_type", "varchar")
        .config_override("auth.default_policy", "anonymous")
        .plugin(SessionPlugin::backend(session_backend.clone()))
        .plugin(
            AuthPlugin::new()
                .with_store(auth_store.clone(), accounts.clone())
                .with_sessions(),
        )
        .plugin(LivecellPlugin::new())
        .plugin(FlyAccountPlugin::new(accounts.clone()))
        .boot_http(kxed_core::http::Router::new(), None)
        .await
        .unwrap();

    let auth = running.require_state::<AuthSessions>().unwrap();
    let records = Arc::new(SessionRecords::new(session_backend.clone()));
    let session = crate::session::Session::new(None, records, None);
    let info = auth
        .login(
            &session,
            AuthPrincipal::new("alice").with_security_stamp("1"),
            LoginOptions::default(),
        )
        .await
        .unwrap();

    crate::auth::request_cache::scope(async {
        auth_store.reset();
        assert!(auth.authenticate_session(&session).await.unwrap().is_some());
        assert_eq!(auth_store.loads(), 2);
        assert!(auth.session(&info.id).await.unwrap().is_some());
        assert_eq!(auth_store.loads(), 2);

        auth.revoke("alice", RevokeScope::Session(info.id.clone()))
            .await
            .unwrap();
        assert!(auth.session(&info.id).await.unwrap().is_none());
        assert!(auth.authenticate_session(&session).await.unwrap().is_none());
    })
    .await;
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn accessible_apps_authorizes_concurrently_and_preserves_order() {
    let peak = Arc::new(AtomicUsize::new(0));
    let authorizer: Arc<dyn Authorizer> = Arc::new(BarrierAppAuthorizer {
        barrier: Arc::new(Barrier::new(4)),
        in_flight: Arc::new(AtomicUsize::new(0)),
        peak: peak.clone(),
        denied_slug: "beta",
    });
    let accounts = Arc::new(
        FlyAccounts::new(
            "/account",
            "/t/{tenant}/work",
            Arc::new(Directory::default()),
        )
        .unwrap()
        .with_accessible_apps([
            AppLink::new("Alpha", "/alpha").slug("alpha"),
            AppLink::new("Beta", "/beta").slug("beta"),
            AppLink::new("Gamma", "/gamma").slug("gamma"),
            AppLink::new("Delta", "/delta").slug("delta"),
        ]),
    );
    let mut running = PluginHarness::new()
        .config_override("audit.actor_id_type", "varchar")
        .config_override("auth.default_policy", "anonymous")
        .plugin(SessionPlugin::new())
        .plugin(
            AuthPlugin::new()
                .with_authorizer(authorizer)
                .with_store(
                    Arc::new(MemoryAuthStore::new(256).unwrap()),
                    accounts.clone(),
                )
                .with_sessions(),
        )
        .plugin(LivecellPlugin::new())
        .plugin(FlyAccountPlugin::new(accounts.clone()))
        .boot_http(kxed_core::http::Router::new(), None)
        .await
        .unwrap();

    let auth = running.require_state::<AuthSessions>().unwrap();
    let mut browser = Browser {
        router: running.http().unwrap(),
        cookie: None,
    };
    let login = browser.get("/account/login").await;
    let _ = browser
        .post(
            "/account/login",
            &login.csrf(),
            &[("username", "alice"), ("password", "correct-password")],
        )
        .await;
    let active = auth.sessions("alice").await.unwrap();
    let current = active.first().expect("logged-in session");
    let mut viewer = Viewer::authenticated("alice")
        .with_guard(auth.guard().as_str())
        .with_auth_session(current.id.as_str());
    if let Some(tenant) = current.tenant.as_deref() {
        viewer = viewer.with_tenant(tenant);
    }

    let apps = accounts.accessible_apps(&viewer).await;
    let slugs: Vec<_> = apps.iter().filter_map(AppLink::slug_text).collect();
    assert_eq!(slugs, vec!["alpha", "gamma", "delta"]);
    assert_eq!(peak.load(Ordering::SeqCst), 4);
    running.shutdown().await.unwrap();
}
