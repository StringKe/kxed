use super::support::request;
use crate::{
    LoadedRecord, MokaStore, Session, SessionBackend, SessionConfig, SessionMetrics, SessionPlugin,
    SessionStoreHandle, StoredRecord,
};
use axum::http::header::SET_COOKIE;
use axum::http::StatusCode;
use axum::routing::get;
use axum::Router;
use kxed_core::testing::PluginHarness;
use kxed_core::ConfigLoader;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tower::ServiceExt;
use tower_sessions::session::Id;
use tower_sessions::session_store;

#[derive(Debug)]
struct HangingBackend {
    inner: MokaStore,
    hung: Arc<AtomicBool>,
}

impl HangingBackend {
    async fn gate(&self) {
        if self.hung.load(Ordering::SeqCst) {
            std::future::pending::<()>().await;
        }
    }
}

#[async_trait::async_trait]
impl SessionBackend for HangingBackend {
    async fn create(&self, id: &Id, record: &StoredRecord) -> session_store::Result<bool> {
        self.gate().await;
        self.inner.create(id, record).await
    }

    async fn save(&self, id: &Id, record: &StoredRecord) -> session_store::Result<()> {
        self.gate().await;
        self.inner.save(id, record).await
    }

    async fn load(&self, id: &Id, max_bytes: usize) -> session_store::Result<LoadedRecord> {
        self.gate().await;
        self.inner.load(id, max_bytes).await
    }

    async fn delete(&self, id: &Id) -> session_store::Result<()> {
        self.gate().await;
        self.inner.delete(id).await
    }
}

async fn mark(session: Session) -> StatusCode {
    match session.insert("seen", true).await {
        Ok(()) => StatusCode::OK,
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR,
    }
}

/// 卡住的 backend 在 `session.backend_timeout_ms` 内让请求以 503 结束，并按操作计入 backend 错误。
#[tokio::test]
async fn a_hung_backend_answers_503_within_the_backend_timeout() {
    let hung = Arc::new(AtomicBool::new(false));
    let backend = HangingBackend {
        inner: MokaStore::new(8, 8),
        hung: hung.clone(),
    };
    let mut running = PluginHarness::new()
        .config_override("session.backend_timeout_ms", 100)
        .plugin(SessionPlugin::with_backend(backend))
        .boot_http(Router::new().route("/", get(mark)), None)
        .await
        .unwrap();
    let metrics = running.state::<SessionMetrics>().unwrap();
    let handle = running.state::<SessionStoreHandle>().unwrap();
    let router = running.http().unwrap();
    let first = router.clone().oneshot(request(None)).await.unwrap();
    assert_eq!(first.status(), StatusCode::OK);
    let set_cookie = first.headers()[SET_COOKIE].to_str().unwrap();
    let cookie = set_cookie.split(';').next().unwrap().to_owned();
    let id = cookie.split_once('=').unwrap().1.to_owned();

    hung.store(true, Ordering::SeqCst);
    for (cookie, op) in [(None, "create"), (Some(cookie.as_str()), "load")] {
        let started = Instant::now();
        let pending = router.clone().oneshot(request(cookie));
        let response = tokio::time::timeout(Duration::from_secs(5), pending)
            .await
            .expect("a hung backend must not hold the request past its timeout")
            .unwrap();
        let elapsed = started.elapsed();
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE, "{op}");
        assert!(response.headers().get(SET_COOKIE).is_none(), "{op}");
        assert!(elapsed < Duration::from_secs(2), "{op}: {elapsed:?}");
        assert_eq!(metrics.backend_errors(op), 1, "{op}");
    }
    let read = tokio::time::timeout(Duration::from_secs(5), handle.read(&id, "seen"))
        .await
        .expect("a hung backend must not hold a store handle read past its timeout");
    assert!(read.is_err());
    assert_eq!(metrics.backend_errors("load"), 2);

    hung.store(false, Ordering::SeqCst);
    let recovered = router.oneshot(request(Some(&cookie))).await.unwrap();
    assert_eq!(recovered.status(), StatusCode::OK);
    running.shutdown().await.unwrap();
}

#[test]
fn backend_timeout_defaults_and_rejects_out_of_range_values() {
    let defaults = ConfigLoader::testing().load().unwrap();
    assert_eq!(
        defaults
            .section::<SessionConfig>()
            .unwrap()
            .backend_timeout_ms,
        5_000
    );
    for value in [0_u64, 300_001] {
        let message = ConfigLoader::testing()
            .with_override("session.backend_timeout_ms", value)
            .unwrap()
            .load()
            .unwrap()
            .section::<SessionConfig>()
            .err()
            .expect("an out of range backend timeout must fail closed")
            .to_string();
        assert!(message.contains("backend_timeout_ms"), "{message}");
    }
}
