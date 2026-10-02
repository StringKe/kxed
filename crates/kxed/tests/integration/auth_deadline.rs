use axum::body::Body;
use axum::http::header::{COOKIE, SET_COOKIE};
use axum::http::{Request, StatusCode};
use axum::routing::get;
use axum::Router;
use kxed::plugins::auth::{
    AuthGuard, AuthGuards, AuthPlugin, AuthPrincipal, LoginOptions, MemoryAuthStore,
};
use kxed::plugins::security::SecurityPlugin;
use kxed::plugins::session::tower_sessions::session::Id;
use kxed::plugins::session::tower_sessions::session_store;
use kxed::plugins::session::{
    LoadedRecord, MokaStore, Session, SessionBackend, SessionPlugin, StoredRecord,
};
use kxed::testing::PluginHarness;
use kxed::RequestContext;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

type BackendFuture<'a, T> = Pin<Box<dyn Future<Output = session_store::Result<T>> + Send + 'a>>;

/// `save` 在 `slow` 打开期间一直挂住，create、load 与 delete 照常。
#[derive(Debug)]
struct SlowSave {
    inner: MokaStore,
    slow: Arc<AtomicBool>,
}

impl SessionBackend for SlowSave {
    fn create<'a, 'b, 'c, 'f>(
        &'a self,
        id: &'b Id,
        record: &'c StoredRecord,
    ) -> BackendFuture<'f, bool>
    where
        'a: 'f,
        'b: 'f,
        'c: 'f,
        Self: 'f,
    {
        self.inner.create(id, record)
    }

    fn save<'a, 'b, 'c, 'f>(
        &'a self,
        id: &'b Id,
        record: &'c StoredRecord,
    ) -> BackendFuture<'f, ()>
    where
        'a: 'f,
        'b: 'f,
        'c: 'f,
        Self: 'f,
    {
        Box::pin(async move {
            if self.slow.load(Ordering::SeqCst) {
                std::future::pending::<()>().await;
            }
            self.inner.save(id, record).await
        })
    }

    fn load<'a, 'b, 'f>(
        &'a self,
        id: &'b Id,
        max_bytes: usize,
    ) -> BackendFuture<'f, LoadedRecord>
    where
        'a: 'f,
        'b: 'f,
        Self: 'f,
    {
        self.inner.load(id, max_bytes)
    }

    fn delete<'a, 'b, 'f>(&'a self, id: &'b Id) -> BackendFuture<'f, ()>
    where
        'a: 'f,
        'b: 'f,
        Self: 'f,
    {
        self.inner.delete(id)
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
    match sessions
        .login(&session, AuthPrincipal::new(subject), LoginOptions::default())
        .await
    {
        Ok(_) => StatusCode::OK,
        Err(_) => StatusCode::SERVICE_UNAVAILABLE,
    }
}

async fn who(context: RequestContext) -> String {
    context.identities().map_or_else(String::new, |set| {
        let guards: Vec<_> = set
            .iter()
            .map(|identity| identity.guard().to_string())
            .collect();
        guards.join(",")
    })
}

async fn send(
    router: &Router,
    path: &str,
    cookie: Option<&str>,
) -> (StatusCode, String, Option<String>) {
    let mut request = Request::builder().uri(path);
    if let Some(cookie) = cookie {
        request = request.header(COOKIE, cookie);
    }
    let mut router = router.clone();
    let request = request.body(Body::empty()).unwrap();
    let response = tower_service::Service::call(&mut router, request)
        .await
        .unwrap();
    let status = response.status();
    let cookie = response.headers().get(SET_COOKIE).map(|value| {
        value
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_owned()
    });
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    (status, String::from_utf8(body.to_vec()).unwrap(), cookie)
}

/// 登录轮换出的新 ID 已创建、旧 ID 已删除后 `security.request_timeout_ms` 到期：503 仍带新 ID 的 cookie，
/// 同一 cookie 上先登录的 guard 凭它保持登录。
#[tokio::test]
async fn a_login_past_the_request_deadline_still_delivers_the_rotated_cookie() {
    let slow = Arc::new(AtomicBool::new(false));
    let backend = SlowSave {
        inner: MokaStore::new(16, 16),
        slow: slow.clone(),
    };
    let admin = AuthGuard::new("admin")
        .unwrap()
        .with_store(Arc::new(MemoryAuthStore::new(16).unwrap()))
        .with_sessions();
    let auth = AuthPlugin::new()
        .with_store(Arc::new(MemoryAuthStore::new(16).unwrap()))
        .with_sessions()
        .guard(admin);
    let routes = Router::new()
        .route(
            "/login/user",
            get(|c: RequestContext, s: Session| login(c, s, "user", "alice")),
        )
        .route(
            "/login/admin",
            get(|c: RequestContext, s: Session| login(c, s, "admin", "root")),
        )
        .route("/who", get(who));
    let mut running = PluginHarness::new()
        .config_override("audit.actor_id_type", "varchar")
        .config_override("security.request_timeout_ms", 1_000)
        .plugin(SecurityPlugin::new())
        .plugin(SessionPlugin::with_backend(backend))
        .plugin(auth)
        .boot_http(routes, None)
        .await
        .unwrap();
    let router = running.http().unwrap();
    let user = send(&router, "/login/user", None).await.2.unwrap();
    assert_eq!(send(&router, "/who", Some(&user)).await.1, "user");

    slow.store(true, Ordering::SeqCst);
    let (status, _, rotated) = send(&router, "/login/admin", Some(&user)).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    let rotated = rotated.expect("the deadline 503 must carry the rotated session cookie");
    assert_ne!(rotated, user);

    slow.store(false, Ordering::SeqCst);
    assert_eq!(send(&router, "/who", Some(&rotated)).await.1, "user");
    assert_eq!(send(&router, "/who", Some(&user)).await.1, "");
    running.shutdown().await.unwrap();
}
