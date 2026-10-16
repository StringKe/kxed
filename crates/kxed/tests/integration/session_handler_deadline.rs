//! 核心 `server.http.handler_timeout` 与 SessionPlugin 的 ID 轮换：504 仍带新 ID 的 cookie。

use crate::transport_limits::transport_config;
use kxed::axum::routing::get;
use kxed::http::RequestContext;
use kxed::plugins::auth::{
    AuthError, AuthGuard, AuthGuards, AuthPlugin, AuthPrincipal, AuthSessionValidator,
    LoginOptions, MemoryAuthStore, StoredAuthSession,
};
use kxed::plugins::session::tower_sessions::session_store;
use kxed::plugins::session::{
    LoadedRecord, MemorySessionStore, Session, SessionBackend, SessionKey, SessionPlugin,
    StoredRecord,
};
use kxed::serde_json::json;
use kxed::App;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

struct Anyone;

impl AuthSessionValidator for Anyone {
    async fn is_valid(&self, _: &StoredAuthSession) -> Result<bool, AuthError> {
        Ok(true)
    }
}

/// `save` 在 `slow` 打开期间一直挂住，create、load 与 delete 照常。
#[derive(Debug)]
struct SlowSave {
    inner: MemorySessionStore,
    slow: Arc<AtomicBool>,
}

impl SessionBackend for SlowSave {
    async fn create(&self, key: SessionKey, record: &StoredRecord) -> session_store::Result<bool> {
        self.inner.create(key, record).await
    }

    async fn save(&self, key: SessionKey, record: &StoredRecord) -> session_store::Result<()> {
        if self.slow.load(Ordering::SeqCst) {
            std::future::pending::<()>().await;
        }
        self.inner.save(key, record).await
    }

    async fn load(&self, key: SessionKey, max_bytes: usize) -> session_store::Result<LoadedRecord> {
        self.inner.load(key, max_bytes).await
    }

    async fn delete(&self, key: SessionKey) -> session_store::Result<()> {
        self.inner.delete(key).await
    }
}

async fn login(context: RequestContext, session: Session, guard: &str, subject: &str) -> String {
    let sessions = context
        .state::<AuthGuards>()
        .unwrap()
        .get(guard)
        .unwrap()
        .clone();
    let options = LoginOptions::default();
    match sessions
        .login(&session, AuthPrincipal::new(subject), options)
        .await
    {
        Ok(_) => "ok".to_owned(),
        Err(error) => format!("login failed: {error}"),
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

struct Reply {
    status: u16,
    body: String,
    cookie: Option<String>,
}

async fn send(addr: SocketAddr, path: &str, cookie: Option<&str>) -> Reply {
    let cookie = cookie.map_or_else(String::new, |value| format!("Cookie: {value}\r\n"));
    let request =
        format!("GET {path} HTTP/1.1\r\nHost: {addr}\r\n{cookie}Connection: close\r\n\r\n");
    let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut response = Vec::new();
    tokio::time::timeout(
        kxed_core::testing::EVENT_LIMIT,
        stream.read_to_end(&mut response),
    )
    .await
    .expect("response in time")
    .unwrap();
    let response = String::from_utf8_lossy(&response).into_owned();
    let (head, body) = response.split_once("\r\n\r\n").unwrap();
    let status = head.split(' ').nth(1).unwrap().parse().unwrap();
    let cookie = head.lines().find_map(|line| {
        let (name, value) = line.split_once(':')?;
        name.eq_ignore_ascii_case("set-cookie")
            .then(|| value.trim().split(';').next().unwrap().to_owned())
    });
    Reply {
        status,
        body: body.to_owned(),
        cookie,
    }
}

/// 登录轮换出的新 ID 已创建、旧 ID 已删除后核心 handler 期限到期：504 仍带新 ID 的 cookie，
/// 同一 cookie 上先登录的 guard 凭它保持登录，旧 cookie 失效。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_login_past_the_handler_deadline_still_delivers_the_rotated_cookie() {
    let slow = Arc::new(AtomicBool::new(false));
    let backend = SlowSave {
        inner: MemorySessionStore::new(16, 16),
        slow: slow.clone(),
    };
    let admin = AuthGuard::new("admin")
        .unwrap()
        .with_store(MemoryAuthStore::new(16).unwrap(), Arc::new(Anyone))
        .with_sessions();
    let auth = AuthPlugin::new()
        .with_store(MemoryAuthStore::new(16).unwrap(), Arc::new(Anyone))
        .with_sessions()
        .guard(admin);
    let routes = kxed::axum::Router::new()
        .route(
            "/login/user",
            get(|c: RequestContext, s: Session| login(c, s, "user", "alice")),
        )
        .route(
            "/login/admin",
            get(|c: RequestContext, s: Session| login(c, s, "admin", "root")),
        )
        .route("/who", get(who));
    let running = App::new()
        .config(transport_config(&[
            ("server.http.handler_timeout", json!("1s")),
            ("audit.actor_id_type", json!("varchar")),
            ("auth.anonymous_paths", json!(["/login", "/who"])),
        ]))
        .plugin(SessionPlugin::backend(backend))
        .plugin(auth)
        .axum_router(routes)
        .start()
        .await
        .expect("start");
    let addr = running.http;
    let first = send(addr, "/login/user", None).await;
    assert_eq!((first.status, first.body.as_str()), (200, "ok"));
    let user = first.cookie.expect("login sets the session cookie");
    assert_eq!(send(addr, "/who", Some(&user)).await.body, "user");

    slow.store(true, Ordering::SeqCst);
    let timed_out = send(addr, "/login/admin", Some(&user)).await;
    assert_eq!(timed_out.status, 504);
    let rotated = timed_out
        .cookie
        .expect("the deadline 504 must carry the rotated session cookie");
    assert_ne!(rotated, user);

    slow.store(false, Ordering::SeqCst);
    assert_eq!(send(addr, "/who", Some(&rotated)).await.body, "user");
    assert_eq!(send(addr, "/who", Some(&user)).await.body, "");
    running.shutdown().await.expect("shutdown");
}
