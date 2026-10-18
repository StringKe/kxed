//! 登录页 GET 只在存下的原地址要变时写 session：没有 cookie 又没有要记的地址时不新建记录，同一个地址不重写；
//! 要写而 session 存储写不进时回 503 `authentication_unavailable`，其余请求不经这条路。

use super::{accepting, call, routes, store, BROWSER};
use crate::{AuthGuards, AuthPlugin, AuthPrincipal, LoginOptions};
use axum::body::Body;
use axum::http::header::{ACCEPT, COOKIE, SET_COOKIE};
use axum::http::{Method, Request, StatusCode};
use axum::Router;
use kxed_core::testing::{PluginHarness, RunningPluginHarness};
use kxed_core::ExposeSecret;
use kxed_plugin_session::tower_sessions::session_store::{self, Error};
use kxed_plugin_session::{
    LoadedRecord, MemorySessionStore, SessionBackend, SessionKey, SessionPlugin, StoredRecord,
};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use tower::ServiceExt;

/// 数下每次写入的内存 store；`down` 打开时写入失败，读取照常。
#[derive(Clone, Debug)]
struct CountedStore {
    inner: MemorySessionStore,
    creates: Arc<AtomicUsize>,
    writes: Arc<AtomicUsize>,
    down: Arc<AtomicBool>,
}

impl CountedStore {
    fn new() -> Self {
        Self {
            inner: MemorySessionStore::new(64, 64),
            creates: Arc::default(),
            writes: Arc::default(),
            down: Arc::default(),
        }
    }

    fn write(&self) -> session_store::Result<()> {
        if self.down.load(Ordering::SeqCst) {
            return Err(Error::Backend("scripted write outage".to_owned()));
        }
        self.writes.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }

    fn writes(&self) -> usize {
        self.writes.load(Ordering::SeqCst)
    }
}

impl SessionBackend for CountedStore {
    async fn create(&self, key: SessionKey, record: &StoredRecord) -> session_store::Result<bool> {
        self.write()?;
        self.creates.fetch_add(1, Ordering::SeqCst);
        self.inner.create(key, record).await
    }

    async fn save(&self, key: SessionKey, record: &StoredRecord) -> session_store::Result<()> {
        self.write()?;
        self.inner.save(key, record).await
    }

    async fn load(&self, key: SessionKey, max_bytes: usize) -> session_store::Result<LoadedRecord> {
        self.inner.load(key, max_bytes).await
    }

    async fn delete(&self, key: SessionKey) -> session_store::Result<()> {
        self.inner.delete(key).await
    }
}

async fn boot(sessions: &CountedStore) -> RunningPluginHarness {
    let auth = AuthPlugin::new()
        .with_store(store(), accepting())
        .with_sessions()
        .with_login_page("/sign-in");
    PluginHarness::new()
        .config_override("audit.actor_id_type", "varchar")
        .config_override("auth.default_policy", "required")
        .plugin(SessionPlugin::backend(sessions.clone()))
        .plugin(auth)
        .boot_http(routes(), None)
        .await
        .unwrap()
}

struct Opened {
    status: StatusCode,
    cookie: Option<String>,
    body: String,
}

async fn open(router: &Router, method: Method, uri: &str, cookie: Option<&str>) -> Opened {
    let mut request = Request::builder()
        .method(method)
        .uri(uri)
        .header(ACCEPT, BROWSER);
    if let Some(cookie) = cookie {
        request = request.header(COOKIE, cookie);
    }
    let response = router
        .clone()
        .oneshot(request.body(Body::empty()).unwrap())
        .await
        .unwrap();
    let cookie = response.headers().get(SET_COOKIE).map(|value| {
        let pair = value.to_str().unwrap().split(';').next().unwrap();
        pair.to_owned()
    });
    let status = response.status();
    let body = axum::body::to_bytes(response.into_body(), 4096)
        .await
        .unwrap();
    Opened {
        status,
        cookie,
        body: String::from_utf8(body.to_vec()).unwrap(),
    }
}

#[tokio::test]
async fn the_login_page_writes_the_session_only_when_the_return_address_changes() {
    let sessions = CountedStore::new();
    let mut running = boot(&sessions).await;
    let router = running.http().unwrap();
    let plain = open(&router, Method::GET, "/sign-in", None).await;
    assert_eq!(plain.status, StatusCode::OK);
    assert_eq!(plain.cookie, None, "a guest without a return address");
    assert_eq!(sessions.writes(), 0, "no session record for crawlers");

    let first = open(&router, Method::GET, "/sign-in?return_to=%2Forders", None).await;
    assert_eq!(first.status, StatusCode::OK);
    let cookie = first.cookie.expect("the return address opens a session");
    assert_eq!(sessions.creates.load(Ordering::SeqCst), 1);
    let stored = sessions.writes();
    let again = "/sign-in?return_to=%2Forders";
    let reopened = open(&router, Method::GET, again, Some(&cookie)).await;
    assert_eq!(reopened.status, StatusCode::OK);
    assert_eq!(
        sessions.writes(),
        stored,
        "the same address is not written again"
    );

    let cleared = open(&router, Method::GET, "/sign-in", Some(&cookie)).await;
    assert_eq!(cleared.status, StatusCode::OK);
    let removed = sessions.writes();
    assert!(removed > stored, "the stale address is removed");
    open(&router, Method::GET, "/sign-in", Some(&cookie)).await;
    assert_eq!(sessions.writes(), removed, "nothing left to remove");
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_failed_session_write_on_the_login_page_answers_503() {
    let sessions = CountedStore::new();
    let mut running = boot(&sessions).await;
    let router = running.http().unwrap();
    sessions.down.store(true, Ordering::SeqCst);
    let remembered = "/sign-in?return_to=%2Forders";
    let failed = open(&router, Method::GET, remembered, None).await;
    assert_eq!(failed.status, StatusCode::SERVICE_UNAVAILABLE);
    let body: serde_json::Value = serde_json::from_str(&failed.body).unwrap();
    assert_eq!(body["error"], "authentication_unavailable", "{body}");
    assert_eq!(failed.cookie, None);

    let plain = open(&router, Method::GET, "/sign-in", None).await;
    assert_eq!(plain.status, StatusCode::OK, "nothing to write");
    let posted = open(&router, Method::POST, remembered, None).await;
    assert_ne!(posted.status, StatusCode::SERVICE_UNAVAILABLE);
    let guards = running.require_state::<AuthGuards>().unwrap();
    let user = guards.get("user").unwrap();
    let issued = user.issue_token(AuthPrincipal::new("alice"), LoginOptions::default());
    let token = issued.await.unwrap().token.expose_secret().to_owned();
    let bearer = call(
        &router,
        Method::GET,
        remembered,
        Some(BROWSER),
        Some(&token),
    )
    .await;
    assert_eq!(bearer, (StatusCode::OK, None), "bearer requests skip it");
    running.shutdown().await.unwrap();
}
