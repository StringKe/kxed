use super::support::request;
use crate::session::{
    LoadedRecord, MemorySessionStore, Session, SessionBackend, SessionBackendOperation, SessionKey,
    SessionMetrics, SessionPlugin, StoredRecord,
};
use axum::http::header::SET_COOKIE;
use axum::http::StatusCode;
use axum::routing::get;
use axum::Router;
use kxed_core::testing::PluginHarness;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tower::ServiceExt;
use tower_sessions::session_store::{self, Error};

#[derive(Debug)]
pub(super) struct FlakyBackend {
    inner: MemorySessionStore,
    down: Arc<AtomicBool>,
    save_down: Arc<AtomicBool>,
}

impl FlakyBackend {
    pub(super) fn new(down: Arc<AtomicBool>, save_down: Arc<AtomicBool>) -> Self {
        Self {
            inner: MemorySessionStore::new(8, 8),
            down,
            save_down,
        }
    }

    fn check(&self) -> session_store::Result<()> {
        if self.down.load(Ordering::SeqCst) {
            Err(Error::Backend("scripted outage".to_owned()))
        } else {
            Ok(())
        }
    }
}

impl SessionBackend for FlakyBackend {
    async fn create(&self, key: SessionKey, record: &StoredRecord) -> session_store::Result<bool> {
        self.check()?;
        self.inner.create(key, record).await
    }

    async fn save(&self, key: SessionKey, record: &StoredRecord) -> session_store::Result<()> {
        self.check()?;
        if self.save_down.load(Ordering::SeqCst) {
            return Err(Error::Backend("scripted save outage".to_owned()));
        }
        self.inner.save(key, record).await
    }

    async fn load(&self, key: SessionKey, max_bytes: usize) -> session_store::Result<LoadedRecord> {
        self.check()?;
        self.inner.load(key, max_bytes).await
    }

    async fn delete(&self, key: SessionKey) -> session_store::Result<()> {
        self.check()?;
        self.inner.delete(key).await
    }
}

async fn mark(session: Session) -> StatusCode {
    match session.insert("seen", true).await {
        Ok(()) => StatusCode::OK,
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR,
    }
}

/// 存储后端在创建、读取或写回阶段故障时，客户端统一收到带 `Retry-After: 1` 的 503 且不下发无效 Cookie。
#[tokio::test]
async fn backend_outages_answer_503_and_are_counted_by_operation() {
    let down = Arc::new(AtomicBool::new(false));
    let backend = FlakyBackend::new(down.clone(), Arc::default());
    let mut running = PluginHarness::new()
        .plugin(SessionPlugin::backend(backend))
        .boot_http(Router::new().route("/", get(mark)), None)
        .await
        .unwrap();
    let metrics = running.state::<SessionMetrics>().unwrap();
    let router = running.http().unwrap();
    let first = router.clone().oneshot(request(None)).await.unwrap();
    assert_eq!(first.status(), StatusCode::OK);
    let set_cookie = first.headers()[SET_COOKIE].to_str().unwrap();
    let cookie = set_cookie.split(';').next().unwrap().to_owned();

    down.store(true, Ordering::SeqCst);
    let unsaved = router.clone().oneshot(request(None)).await.unwrap();
    assert_eq!(unsaved.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(unsaved.headers()["retry-after"], "1");
    assert!(unsaved.headers().get(SET_COOKIE).is_none());
    assert_eq!(
        metrics.backend_error_total(SessionBackendOperation::Create),
        1
    );

    let unread = router
        .clone()
        .oneshot(request(Some(&cookie)))
        .await
        .unwrap();
    assert_eq!(unread.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert!(unread.headers().get(SET_COOKIE).is_none());
    assert_eq!(
        metrics.backend_error_total(SessionBackendOperation::Load),
        1
    );
    assert_eq!(
        metrics.backend_error_total(SessionBackendOperation::Save),
        0
    );
    let text = metrics.render_metrics();
    for line in [
        "kxed_session_backend_error_total{operation=\"create\"} 1\n",
        "kxed_session_backend_error_total{operation=\"load\"} 1\n",
        "kxed_session_backend_error_total{operation=\"delete\"} 0\n",
    ] {
        assert!(text.contains(line), "{text}");
    }

    down.store(false, Ordering::SeqCst);
    let recovered = router.oneshot(request(Some(&cookie))).await.unwrap();
    assert_eq!(recovered.status(), StatusCode::OK);
    assert_eq!(
        metrics.backend_error_total(SessionBackendOperation::Load),
        1
    );
    running.shutdown().await.unwrap();
}

async fn keep_peer(session: Session) -> &'static str {
    session.insert("peer", true).await.unwrap();
    "peer"
}

/// 与登录一样轮换 ID 并保存：新 ID 已 create 成功，轮换前 ID 已删除。
async fn rotate(session: Session) -> &'static str {
    session.cycle_id().await.unwrap();
    session.insert("own", true).await.unwrap();
    session.save().await.unwrap();
    "rotated"
}

async fn read(session: Session) -> String {
    let peer = session.get::<bool>("peer").await.unwrap();
    let own = session.get::<bool>("own").await.unwrap();
    format!("{peer:?}|{own:?}")
}

fn at(path: &str, cookie: Option<&str>) -> axum::extract::Request {
    let mut request = request(cookie);
    *request.uri_mut() = path.parse().unwrap();
    request
}

fn cookie_of(response: &axum::response::Response) -> String {
    let set_cookie = response.headers()[SET_COOKIE].to_str().unwrap();
    set_cookie.split(';').next().unwrap().to_owned()
}

/// handler 内轮换并落库新会话 ID 后若响应阶段再次写回失败，响应返回 503 但仍下发新会话 Cookie，避免客户端停留在已删除的会话上。
#[tokio::test]
async fn failed_response_save_after_rotation_still_delivers_the_new_id() {
    let save_down = Arc::new(AtomicBool::new(false));
    let backend = FlakyBackend::new(Arc::default(), save_down.clone());
    let routes = Router::new()
        .route("/peer", get(keep_peer))
        .route("/rotate", get(rotate))
        .route("/read", get(read));
    let mut running = PluginHarness::new()
        .plugin(SessionPlugin::backend(backend))
        .boot_http(routes, None)
        .await
        .unwrap();
    let router = running.http().unwrap();
    let first = router.clone().oneshot(at("/peer", None)).await.unwrap();
    assert_eq!(first.status(), StatusCode::OK);
    let old = cookie_of(&first);

    save_down.store(true, Ordering::SeqCst);
    let rotated = router
        .clone()
        .oneshot(at("/rotate", Some(&old)))
        .await
        .unwrap();
    assert_eq!(rotated.status(), StatusCode::SERVICE_UNAVAILABLE);
    let new = cookie_of(&rotated);
    assert_ne!(new, old);

    save_down.store(false, Ordering::SeqCst);
    let read = router.oneshot(at("/read", Some(&new))).await.unwrap();
    assert_eq!(read.status(), StatusCode::OK);
    let body = super::support::body(read.into_body()).await;
    assert_eq!(body, "Some(true)|Some(true)");
    running.shutdown().await.unwrap();
}
