use crate::{
    AuthError, AuthFuture, AuthGuard, AuthGuards, AuthPlugin, AuthPrincipal, AuthSessionValidator,
    LoginOptions, MemoryAuthStore, StoredAuthSession,
};
use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use axum::routing::get;
use axum::Router;
use kxed_core::RequestContext;
use kxed_plugin_session::tower_sessions::session::Id;
use kxed_plugin_session::tower_sessions::session_store::{self, Error};
use kxed_plugin_session::{
    LoadedRecord, MokaStore, Session, SessionBackend, SessionPlugin, StoredRecord,
};
use serde_json::json;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tower::ServiceExt;

#[derive(Default)]
struct Outage(AtomicBool);

impl AuthSessionValidator for Outage {
    fn valid<'a>(&'a self, _: &'a StoredAuthSession) -> AuthFuture<'a, bool> {
        Box::pin(async move {
            if self.0.load(Ordering::SeqCst) {
                Err(AuthError::Unavailable)
            } else {
                Ok(true)
            }
        })
    }
}

async fn login(
    context: RequestContext,
    session: Session,
    guard: &str,
    subject: &str,
) -> (StatusCode, &'static str) {
    let guards = context.state::<AuthGuards>().unwrap();
    let sessions = guards.get(guard).unwrap().clone();
    let principal = AuthPrincipal::new(subject);
    match sessions
        .login(&session, principal, LoginOptions::default())
        .await
    {
        Ok(_) => (StatusCode::OK, "ok"),
        Err(_) => (StatusCode::SERVICE_UNAVAILABLE, "unavailable"),
    }
}

pub(super) async fn who(context: RequestContext) -> String {
    context.identities().map_or_else(String::new, |set| {
        let guards: Vec<_> = set
            .iter()
            .map(|identity| identity.guard().to_string())
            .collect();
        guards.join(",")
    })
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
        .route("/who", get(who))
        .route("/admin/who", get(who))
        .route(
            "/marks",
            get(|c: RequestContext| async move { c.identity_unavailable_for("admin").to_string() }),
        )
}

pub(super) async fn send(
    router: &Router,
    path: &str,
    cookie: Option<&str>,
) -> (StatusCode, String, Option<String>) {
    let mut request = Request::builder().uri(path);
    if let Some(cookie) = cookie {
        request = request.header(header::COOKIE, cookie);
    }
    let response = router
        .clone()
        .oneshot(request.body(Body::empty()).unwrap())
        .await
        .unwrap();
    let cookie = response.headers().get(header::SET_COOKIE).map(|value| {
        value
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_owned()
    });
    let status = response.status();
    let body = axum::body::to_bytes(response.into_body(), 1024)
        .await
        .unwrap();
    (status, String::from_utf8(body.to_vec()).unwrap(), cookie)
}

/// admin 的认证存储故障时，同一 cookie 访问匿名路径只缺 admin 身份，要求身份的 admin 路径仍 fail-closed 返回 503。
#[tokio::test]
async fn one_guard_outage_does_not_fail_anonymous_paths_of_the_shared_cookie() {
    let outage = Arc::new(Outage::default());
    let admin = AuthGuard::new("admin")
        .unwrap()
        .with_store(Arc::new(MemoryAuthStore::new(16).unwrap()), outage.clone())
        .with_sessions();
    let plugin = AuthPlugin::new()
        .with_store(
            Arc::new(MemoryAuthStore::new(16).unwrap()),
            super::accepting(),
        )
        .with_sessions()
        .guard(admin);
    let mut running = super::harness()
        .config_override(
            "auth.guard_paths",
            json!([{"prefix": "/admin", "guard": "admin"}]),
        )
        .config_override("auth.required_paths", ["/admin"])
        .plugin(SessionPlugin::new())
        .plugin(plugin)
        .boot_http(routes(), None)
        .await
        .unwrap();
    let router = running.http().unwrap();
    let user = send(&router, "/login/user", None).await.2.unwrap();
    let both = send(&router, "/login/admin", Some(&user)).await.2.unwrap();
    assert_eq!(send(&router, "/who", Some(&both)).await.1, "admin,user");

    outage.0.store(true, Ordering::SeqCst);
    let anonymous = send(&router, "/who", Some(&both)).await;
    assert_eq!(anonymous.0, StatusCode::OK);
    assert_eq!(anonymous.1, "user");
    // 缺席的 admin 身份带不可用标记，读它的一方据此回 503 而不是 401。
    assert_eq!(send(&router, "/marks", Some(&both)).await.1, "true");
    let required = send(&router, "/admin/who", Some(&both)).await;
    assert_eq!(required.0, StatusCode::SERVICE_UNAVAILABLE);

    outage.0.store(false, Ordering::SeqCst);
    assert_eq!(send(&router, "/marks", Some(&both)).await.1, "false");
    assert_eq!(
        send(&router, "/admin/who", Some(&both)).await.1,
        "admin,user"
    );
    running.shutdown().await.unwrap();
}

/// 打开后每次校验都要等另一个 guard 的校验同时到达才放行。
struct Rendezvous {
    armed: AtomicBool,
    barrier: tokio::sync::Barrier,
}

impl AuthSessionValidator for Rendezvous {
    fn valid<'a>(&'a self, _: &'a StoredAuthSession) -> AuthFuture<'a, bool> {
        Box::pin(async move {
            if self.armed.load(Ordering::SeqCst) {
                self.barrier.wait().await;
            }
            Ok(true)
        })
    }
}

/// 同一 cookie 上两个 guard 的认证并发进行：各自的校验只有同时在途才能完成，逐个认证时先认证的 guard 独自等满操作期限后缺席。
#[tokio::test]
async fn cookie_guards_authenticate_concurrently() {
    let rendezvous = Arc::new(Rendezvous {
        armed: AtomicBool::new(false),
        barrier: tokio::sync::Barrier::new(2),
    });
    let admin = AuthGuard::new("admin")
        .unwrap()
        .with_store(
            Arc::new(MemoryAuthStore::new(16).unwrap()),
            rendezvous.clone(),
        )
        .with_sessions();
    let plugin = AuthPlugin::new()
        .with_store(
            Arc::new(MemoryAuthStore::new(16).unwrap()),
            rendezvous.clone(),
        )
        .with_sessions()
        .guard(admin);
    let mut running = super::harness()
        .config_override("auth.stateful.operation_timeout_seconds", 1)
        .config_override("auth.guards.admin.stateful.operation_timeout_seconds", 1)
        .plugin(SessionPlugin::new())
        .plugin(plugin)
        .boot_http(routes(), None)
        .await
        .unwrap();
    let router = running.http().unwrap();
    let user = send(&router, "/login/user", None).await.2.unwrap();
    let both = send(&router, "/login/admin", Some(&user)).await.2.unwrap();

    rendezvous.armed.store(true, Ordering::SeqCst);
    let (status, body, _) = send(&router, "/who", Some(&both)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, "admin,user");
    running.shutdown().await.unwrap();
}

/// session backend 的 save 失败而 create 与 delete 正常，用来复现登录轮换后响应阶段的再次保存失败。
#[derive(Debug)]
struct SaveOutage {
    inner: MokaStore,
    down: Arc<AtomicBool>,
}

#[async_trait::async_trait]
impl SessionBackend for SaveOutage {
    async fn create(&self, id: &Id, record: &StoredRecord) -> session_store::Result<bool> {
        self.inner.create(id, record).await
    }

    async fn save(&self, id: &Id, record: &StoredRecord) -> session_store::Result<()> {
        if self.down.load(Ordering::SeqCst) {
            return Err(Error::Backend("scripted save outage".to_owned()));
        }
        self.inner.save(id, record).await
    }

    async fn load(&self, id: &Id, max_bytes: usize) -> session_store::Result<LoadedRecord> {
        self.inner.load(id, max_bytes).await
    }

    async fn delete(&self, id: &Id) -> session_store::Result<()> {
        self.inner.delete(id).await
    }
}

/// 登录已轮换并保存新 cookie ID 后写入认证 key 的保存失败：503 仍下发新 ID，旧 ID 上的 user 登录随新 ID 迁移，不被登出；
/// 失败的 admin 登录已撤销，新 ID 上没有它的 key。
#[tokio::test]
async fn login_delivers_the_rotated_cookie_when_the_response_save_fails() {
    let down = Arc::new(AtomicBool::new(false));
    let backend = SaveOutage {
        inner: MokaStore::new(16, 16),
        down: down.clone(),
    };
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
    let mut running = super::harness()
        .plugin(SessionPlugin::with_backend(backend))
        .plugin(plugin)
        .boot_http(routes(), None)
        .await
        .unwrap();
    let router = running.http().unwrap();
    let user = send(&router, "/login/user", None).await.2.unwrap();

    down.store(true, Ordering::SeqCst);
    let (status, _, rotated) = send(&router, "/login/admin", Some(&user)).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    let rotated = rotated.expect("the 503 must still carry the rotated cookie id");
    assert_ne!(rotated, user);

    down.store(false, Ordering::SeqCst);
    assert_eq!(send(&router, "/who", Some(&rotated)).await.1, "user");
    running.shutdown().await.unwrap();
}
