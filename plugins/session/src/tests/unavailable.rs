use super::support::request;
use crate::{
    LoadedRecord, MokaStore, Session, SessionBackend, SessionMetrics, SessionPlugin, StoredRecord,
};
use axum::http::header::SET_COOKIE;
use axum::http::StatusCode;
use axum::routing::get;
use axum::Router;
use kxed_core::testing::PluginHarness;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tower::ServiceExt;
use tower_sessions::session::Id;
use tower_sessions::session_store::{self, Error};

#[derive(Debug)]
struct FlakyBackend {
    inner: MokaStore,
    down: Arc<AtomicBool>,
}

impl FlakyBackend {
    fn check(&self) -> session_store::Result<()> {
        if self.down.load(Ordering::SeqCst) {
            Err(Error::Backend("scripted outage".to_owned()))
        } else {
            Ok(())
        }
    }
}

#[async_trait::async_trait]
impl SessionBackend for FlakyBackend {
    async fn create(&self, id: &Id, record: &StoredRecord) -> session_store::Result<bool> {
        self.check()?;
        self.inner.create(id, record).await
    }

    async fn save(&self, id: &Id, record: &StoredRecord) -> session_store::Result<()> {
        self.check()?;
        self.inner.save(id, record).await
    }

    async fn load(&self, id: &Id, max_bytes: usize) -> session_store::Result<LoadedRecord> {
        self.check()?;
        self.inner.load(id, max_bytes).await
    }

    async fn delete(&self, id: &Id) -> session_store::Result<()> {
        self.check()?;
        self.inner.delete(id).await
    }
}

async fn mark(session: Session) -> StatusCode {
    match session.insert("seen", true).await {
        Ok(()) => StatusCode::OK,
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR,
    }
}

/// backend 不可用时无论失败发生在 tower-sessions 的保存还是 handler 的读取，客户端都得到 503 且不下发 cookie；
/// 编码与大小拒绝仍是 500，见 `http` 与 `metrics` 中的超限用例。
#[tokio::test]
async fn backend_outages_answer_503_and_are_counted_by_operation() {
    let down = Arc::new(AtomicBool::new(false));
    let backend = FlakyBackend {
        inner: MokaStore::new(8, 8),
        down: down.clone(),
    };
    let mut running = PluginHarness::new()
        .plugin(SessionPlugin::with_backend(backend))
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
    assert_eq!(metrics.backend_errors("create"), 1);

    let unread = router
        .clone()
        .oneshot(request(Some(&cookie)))
        .await
        .unwrap();
    assert_eq!(unread.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert!(unread.headers().get(SET_COOKIE).is_none());
    assert_eq!(metrics.backend_errors("load"), 1);
    assert_eq!(metrics.backend_errors("save"), 0);
    let text = metrics.render_metrics();
    for line in [
        "kxed_session_backend_errors_total{op=\"create\"} 1\n",
        "kxed_session_backend_errors_total{op=\"load\"} 1\n",
        "kxed_session_backend_errors_total{op=\"delete\"} 0\n",
    ] {
        assert!(text.contains(line), "{text}");
    }

    down.store(false, Ordering::SeqCst);
    let recovered = router.oneshot(request(Some(&cookie))).await.unwrap();
    assert_eq!(recovered.status(), StatusCode::OK);
    assert_eq!(metrics.backend_errors("load"), 1);
    running.shutdown().await.unwrap();
}
