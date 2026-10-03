use super::outage::{send, who};
use crate::{
    AuthError, AuthGuard, AuthGuards, AuthPlugin, AuthPrincipal, LoginOptions, MemoryAuthStore,
};
use axum::http::StatusCode;
use axum::routing::get;
use axum::Router;
use kxed_core::testing::RunningPluginHarness;
use kxed_core::RequestContext;
use kxed_plugin_session::tower_sessions::session::Id;
use kxed_plugin_session::tower_sessions::session_store::{self, Error};
use kxed_plugin_session::{
    LoadedRecord, MokaStore, Session, SessionBackend, SessionPlugin, StoredRecord,
};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

/// create 可持续或只在接下来 `failing_creates` 次失败、load 可单独变慢的 session backend，
/// 并统计 load 调用次数与成功的 create 次数。
#[derive(Debug)]
struct Scripted {
    inner: MokaStore,
    create_down: Arc<AtomicBool>,
    failing_creates: Arc<AtomicUsize>,
    created: Arc<AtomicUsize>,
    slow_load: Arc<AtomicBool>,
    loads: Arc<AtomicUsize>,
}

impl Scripted {
    fn new() -> Self {
        Self {
            inner: MokaStore::new(16, 16),
            create_down: Arc::default(),
            failing_creates: Arc::default(),
            created: Arc::default(),
            slow_load: Arc::default(),
            loads: Arc::default(),
        }
    }
}

#[async_trait::async_trait]
impl SessionBackend for Scripted {
    async fn create(&self, id: &Id, record: &StoredRecord) -> session_store::Result<bool> {
        let once = self
            .failing_creates
            .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1))
            .is_ok();
        if once || self.create_down.load(Ordering::SeqCst) {
            return Err(Error::Backend("scripted create outage".to_owned()));
        }
        let created = self.inner.create(id, record).await?;
        if created {
            self.created.fetch_add(1, Ordering::SeqCst);
        }
        Ok(created)
    }

    async fn save(&self, id: &Id, record: &StoredRecord) -> session_store::Result<()> {
        self.inner.save(id, record).await
    }

    async fn load(&self, id: &Id, max_bytes: usize) -> session_store::Result<LoadedRecord> {
        self.loads.fetch_add(1, Ordering::SeqCst);
        if self.slow_load.load(Ordering::SeqCst) {
            tokio::time::sleep(Duration::from_secs(30)).await;
        }
        self.inner.load(id, max_bytes).await
    }

    async fn delete(&self, id: &Id) -> session_store::Result<()> {
        self.inner.delete(id).await
    }
}

fn status(result: Result<(), AuthError>) -> StatusCode {
    match result {
        Ok(()) => StatusCode::OK,
        Err(AuthError::Unavailable) => StatusCode::SERVICE_UNAVAILABLE,
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR,
    }
}

async fn login(
    context: RequestContext,
    session: Session,
    guard: &str,
    subject: &str,
) -> StatusCode {
    let sessions = context
        .state::<AuthGuards>()
        .unwrap()
        .get(guard)
        .unwrap()
        .clone();
    let result = sessions
        .login(
            &session,
            AuthPrincipal::new(subject),
            LoginOptions::default(),
        )
        .await;
    status(result.map(|_| ()))
}

async fn cycle(context: RequestContext, session: Session) -> StatusCode {
    let sessions = context
        .state::<AuthGuards>()
        .unwrap()
        .get("admin")
        .unwrap()
        .clone();
    status(sessions.cycle_session(&session).await)
}

fn routes() -> Router {
    Router::new()
        .route(
            "/login/user",
            get(|c: RequestContext, s: Session| login(c, s, "user", "alice")),
        )
        .route(
            "/login/admin",
            get(|c: RequestContext, s: Session| login(c, s, "admin", "root")),
        )
        .route("/cycle/admin", get(cycle))
        .route("/who", get(who))
}

async fn boot(backend: Scripted) -> RunningPluginHarness {
    let admin = AuthGuard::new("admin")
        .unwrap()
        .with_store(
            Arc::new(MemoryAuthStore::new(16).unwrap()),
            super::accepting(),
        )
        .with_sessions();
    let plugin = AuthPlugin::new()
        .with_store(
            Arc::new(MemoryAuthStore::new(16).unwrap()),
            super::accepting(),
        )
        .with_sessions()
        .guard(admin);
    super::harness()
        .config_override("session.backend_timeout", "250ms")
        .plugin(SessionPlugin::with_backend(backend))
        .plugin(plugin)
        .boot_http(routes(), None)
        .await
        .unwrap()
}

/// 登录轮换时新 ID 的 create 失败：503 不下发 cookie，旧 ID 与其上的 user 登录原样保留。
#[tokio::test]
async fn login_keeps_the_old_cookie_when_creating_the_rotated_id_fails() {
    let backend = Scripted::new();
    let create_down = backend.create_down.clone();
    let mut running = boot(backend).await;
    let router = running.http().unwrap();
    let user = send(&router, "/login/user", None).await.2.unwrap();

    create_down.store(true, Ordering::SeqCst);
    let (status, _, cookie) = send(&router, "/login/admin", Some(&user)).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(cookie, None);

    create_down.store(false, Ordering::SeqCst);
    assert_eq!(send(&router, "/who", Some(&user)).await.1, "user");
    running.shutdown().await.unwrap();
}

/// 新 ID 的 create 失败一次后后端恢复：撤回登录时不再 create 新 ID，响应不带 cookie，user 留在旧 ID 上。
#[tokio::test]
async fn withdrawing_a_failed_login_rotation_creates_no_new_id() {
    let backend = Scripted::new();
    let (failing, created) = (backend.failing_creates.clone(), backend.created.clone());
    let mut running = boot(backend).await;
    let router = running.http().unwrap();
    let user = send(&router, "/login/user", None).await.2.unwrap();

    failing.store(1, Ordering::SeqCst);
    let before = created.load(Ordering::SeqCst);
    let (status, _, cookie) = send(&router, "/login/admin", Some(&user)).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(cookie, None);
    assert_eq!(created.load(Ordering::SeqCst), before);
    assert_eq!(send(&router, "/who", Some(&user)).await.1, "user");
    running.shutdown().await.unwrap();
}

/// `cycle_session` 的新 ID create 失败：503 不下发 cookie，同一 cookie 上两个 guard 都保持登录。
#[tokio::test]
async fn cycle_session_keeps_every_guard_when_creating_the_rotated_id_fails() {
    let backend = Scripted::new();
    let create_down = backend.create_down.clone();
    let mut running = boot(backend).await;
    let router = running.http().unwrap();
    let user = send(&router, "/login/user", None).await.2.unwrap();
    let both = send(&router, "/login/admin", Some(&user)).await.2.unwrap();
    assert_eq!(send(&router, "/who", Some(&both)).await.1, "admin,user");

    create_down.store(true, Ordering::SeqCst);
    let (status, _, cookie) = send(&router, "/cycle/admin", Some(&both)).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(cookie, None);

    create_down.store(false, Ordering::SeqCst);
    assert_eq!(send(&router, "/who", Some(&both)).await.1, "admin,user");
    running.shutdown().await.unwrap();
}

/// 匿名路径上两个 cookie guard 读同一个 session：第一次 load 超时后，同一请求不再调用 backend。
#[tokio::test]
async fn guards_on_an_anonymous_path_share_one_failed_session_load() {
    let backend = Scripted::new();
    let (slow_load, loads) = (backend.slow_load.clone(), backend.loads.clone());
    let mut running = boot(backend).await;
    let router = running.http().unwrap();
    let user = send(&router, "/login/user", None).await.2.unwrap();
    let both = send(&router, "/login/admin", Some(&user)).await.2.unwrap();

    slow_load.store(true, Ordering::SeqCst);
    let before = loads.load(Ordering::SeqCst);
    let (status, body, _) = send(&router, "/who", Some(&both)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, "");
    assert_eq!(loads.load(Ordering::SeqCst) - before, 1);
    running.shutdown().await.unwrap();
}
