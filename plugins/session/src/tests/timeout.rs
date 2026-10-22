use super::support::request;
use crate::{
    LoadedRecord, MemorySessionStore, Session, SessionBackend, SessionBackendOperation,
    SessionConfig, SessionKey, SessionMetrics, SessionPlugin, SessionReader, StoredRecord,
};
use axum::http::header::SET_COOKIE;
use axum::http::StatusCode;
use axum::routing::get;
use axum::Router;
use kxed_core::testing::{geometric_midpoint, PluginHarness, EVENT_LIMIT};
use kxed_core::ConfigLoader;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tower::ServiceExt;
use tower_sessions::session::Id;
use tower_sessions::session_store;

#[derive(Debug)]
struct HangingBackend {
    inner: MemorySessionStore,
    hung: Arc<AtomicBool>,
}

impl HangingBackend {
    async fn gate(&self) {
        if self.hung.load(Ordering::SeqCst) {
            std::future::pending::<()>().await;
        }
    }
}

impl SessionBackend for HangingBackend {
    async fn create(&self, key: SessionKey, record: &StoredRecord) -> session_store::Result<bool> {
        self.gate().await;
        self.inner.create(key, record).await
    }

    async fn save(&self, key: SessionKey, record: &StoredRecord) -> session_store::Result<()> {
        self.gate().await;
        self.inner.save(key, record).await
    }

    async fn load(&self, key: SessionKey, max_bytes: usize) -> session_store::Result<LoadedRecord> {
        self.gate().await;
        self.inner.load(key, max_bytes).await
    }

    async fn delete(&self, key: SessionKey) -> session_store::Result<()> {
        self.gate().await;
        self.inner.delete(key).await
    }
}

async fn mark(session: Session) -> StatusCode {
    match session.insert("seen", true).await {
        Ok(()) => StatusCode::OK,
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR,
    }
}

/// 卡住的 backend 在 `session.backend_timeout` 内让请求以 503 结束，并按操作计入 backend 错误。
#[tokio::test]
async fn a_hung_backend_answers_503_within_the_backend_timeout() {
    let hung = Arc::new(AtomicBool::new(false));
    let backend = HangingBackend {
        inner: MemorySessionStore::new(8, 8),
        hung: hung.clone(),
    };
    let mut running = PluginHarness::new()
        .config_override("session.backend_timeout", "100ms")
        .plugin(SessionPlugin::backend(backend))
        .boot_http(Router::new().route("/", get(mark)), None)
        .await
        .unwrap();
    let metrics = running.state::<SessionMetrics>().unwrap();
    let handle = running.state::<SessionReader>().unwrap();
    let router = running.http().unwrap();
    let first = router.clone().oneshot(request(None)).await.unwrap();
    assert_eq!(first.status(), StatusCode::OK);
    let set_cookie = first.headers()[SET_COOKIE].to_str().unwrap();
    let cookie = set_cookie.split(';').next().unwrap().to_owned();
    let id: Id = cookie.split_once('=').unwrap().1.parse().unwrap();

    hung.store(true, Ordering::SeqCst);
    // 快侧是 100ms 的 backend_timeout，慢侧是卡住的 backend 一直不返回，由 EVENT_LIMIT 兜底。
    let bound = geometric_midpoint(Duration::from_millis(100), EVENT_LIMIT);
    for (cookie, operation) in [
        (None, SessionBackendOperation::Create),
        (Some(cookie.as_str()), SessionBackendOperation::Load),
    ] {
        let started = Instant::now();
        let pending = router.clone().oneshot(request(cookie));
        let response = tokio::time::timeout(EVENT_LIMIT, pending)
            .await
            .expect("a hung backend must not hold the request past its timeout")
            .unwrap();
        let elapsed = started.elapsed();
        assert_eq!(
            response.status(),
            StatusCode::SERVICE_UNAVAILABLE,
            "{operation:?}"
        );
        assert!(
            response.headers().get(SET_COOKIE).is_none(),
            "{operation:?}"
        );
        assert!(elapsed < bound, "{operation:?}: {elapsed:?}");
        assert_eq!(metrics.backend_error_total(operation), 1, "{operation:?}");
    }
    let read = tokio::time::timeout(EVENT_LIMIT, handle.read(SessionKey::of(&id), "seen"))
        .await
        .expect("a hung backend must not hold a store handle read past its timeout");
    assert!(read.is_err());
    assert_eq!(
        metrics.backend_error_total(SessionBackendOperation::Load),
        2
    );

    hung.store(false, Ordering::SeqCst);
    let recovered = router.oneshot(request(Some(&cookie))).await.unwrap();
    assert_eq!(recovered.status(), StatusCode::OK);
    running.shutdown().await.unwrap();
}

/// `oversized` 后 load 一律返回超限、delete 卡住不返回；统计两者的调用次数。
#[derive(Debug)]
struct StuckOversized {
    inner: MemorySessionStore,
    oversized: Arc<AtomicBool>,
    loads: Arc<AtomicUsize>,
    deletes: Arc<AtomicUsize>,
}

impl SessionBackend for StuckOversized {
    async fn create(&self, key: SessionKey, record: &StoredRecord) -> session_store::Result<bool> {
        self.inner.create(key, record).await
    }

    async fn save(&self, key: SessionKey, record: &StoredRecord) -> session_store::Result<()> {
        self.inner.save(key, record).await
    }

    async fn load(&self, key: SessionKey, max_bytes: usize) -> session_store::Result<LoadedRecord> {
        self.loads.fetch_add(1, Ordering::SeqCst);
        if self.oversized.load(Ordering::SeqCst) {
            return Ok(LoadedRecord::Oversized);
        }
        self.inner.load(key, max_bytes).await
    }

    async fn delete(&self, key: SessionKey) -> session_store::Result<()> {
        self.deletes.fetch_add(1, Ordering::SeqCst);
        if self.oversized.load(Ordering::SeqCst) {
            std::future::pending::<()>().await;
        }
        self.inner.delete(key).await
    }
}

/// 两个 guard 依次读同一个 cookie session。
async fn read_twice(session: Session) -> StatusCode {
    if session.id().is_none() {
        session.insert("seen", true).await.unwrap();
        return StatusCode::OK;
    }
    let first = session.get::<bool>("seen").await;
    let second = session.get::<bool>("seen").await;
    if first.is_ok() || second.is_ok() {
        StatusCode::OK
    } else {
        StatusCode::INTERNAL_SERVER_ERROR
    }
}

/// 超限记录的删除超时后，同一请求的第二次读取不再调用 backend：load 与 delete 各一次，请求只等一轮期限。
#[tokio::test]
async fn a_timed_out_delete_of_an_oversized_record_is_not_retried_by_the_next_guard() {
    let backend = StuckOversized {
        inner: MemorySessionStore::new(8, 8),
        oversized: Arc::default(),
        loads: Arc::default(),
        deletes: Arc::default(),
    };
    let (oversized, loads, deletes) = (
        backend.oversized.clone(),
        backend.loads.clone(),
        backend.deletes.clone(),
    );
    let mut running = PluginHarness::new()
        .config_override("session.backend_timeout", "100ms")
        .plugin(SessionPlugin::backend(backend))
        .boot_http(Router::new().route("/", get(read_twice)), None)
        .await
        .unwrap();
    let router = running.http().unwrap();
    let first = router.clone().oneshot(request(None)).await.unwrap();
    assert_eq!(first.status(), StatusCode::OK);
    let set_cookie = first.headers()[SET_COOKIE].to_str().unwrap();
    let cookie = set_cookie.split(';').next().unwrap().to_owned();

    oversized.store(true, Ordering::SeqCst);
    let (loaded, deleted) = (loads.load(Ordering::SeqCst), deletes.load(Ordering::SeqCst));
    let pending = router.oneshot(request(Some(&cookie)));
    let response = tokio::time::timeout(EVENT_LIMIT, pending)
        .await
        .expect("a stuck delete must not hold the request past its timeout")
        .unwrap();
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(loads.load(Ordering::SeqCst) - loaded, 1);
    assert_eq!(deletes.load(Ordering::SeqCst) - deleted, 1);
    running.shutdown().await.unwrap();
}

#[test]
fn backend_timeout_defaults_and_rejects_out_of_range_values() {
    let defaults = ConfigLoader::testing().load().unwrap();
    assert_eq!(
        defaults.config::<SessionConfig>().unwrap().backend_timeout,
        std::time::Duration::from_secs(5)
    );
    for value in ["0s", "300001ms"] {
        let message = ConfigLoader::testing()
            .with_override("session.backend_timeout", value)
            .unwrap()
            .load()
            .unwrap()
            .config::<SessionConfig>()
            .err()
            .expect("an out of range backend timeout must fail closed")
            .to_string();
        assert!(message.contains("backend_timeout"), "{message}");
    }
}
