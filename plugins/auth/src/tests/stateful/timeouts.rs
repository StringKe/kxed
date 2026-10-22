use crate::{
    AuthAudit, AuthError, AuthMetrics, AuthOutcome, AuthPlugin, AuthPrincipal, AuthSessions,
    AuthStore, AuthStoreOrigin, LoginOptions, LoginPolicy, MemoryAuthStore, RevokeScope,
    StoredAuthSession, UnavailableCause,
};
use axum::{
    body::Body,
    http::{Request, StatusCode},
    routing::get,
    Router,
};
use kxed_core::ExposeSecret;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tower::ServiceExt;

struct HungStore {
    inner: MemoryAuthStore,
    hung: AtomicBool,
}

impl HungStore {
    async fn gate(&self) {
        if self.hung.load(Ordering::SeqCst) {
            std::future::pending::<()>().await;
        }
    }
}

impl AuthStore for HungStore {
    async fn health(&self) -> Result<(), AuthError> {
        self.gate().await;
        self.inner.health().await
    }
    async fn issue(
        &self,
        record: StoredAuthSession,
        policy: LoginPolicy,
        limit: usize,
        audit: &AuthAudit,
    ) -> Result<(), AuthError> {
        self.inner.issue(record, policy, limit, audit).await
    }
    async fn replace(
        &self,
        current: &str,
        record: StoredAuthSession,
        audit: &AuthAudit,
    ) -> Result<bool, AuthError> {
        self.inner.replace(current, record, audit).await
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
        self.gate().await;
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

/// 请求路径上卡住的存储在 `operation_timeout` 内得到 `StoreTimeout` 与 503，
/// 超时按请求与后台分开计数，后台探测的超时不混进请求路径。
#[tokio::test]
async fn a_hung_store_answers_503_within_the_operation_timeout() {
    let store = Arc::new(HungStore {
        inner: MemoryAuthStore::new(16).unwrap(),
        hung: AtomicBool::new(false),
    });
    let mut running = super::harness()
        .config_override("auth.required_paths", ["/private"])
        .config_override("auth.stateful.operation_timeout", "1s")
        .config_override("auth.stateful.cleanup_interval", "1h")
        .plugin(AuthPlugin::new().with_store(store.clone(), super::accepting()))
        .boot_http(
            Router::new().route("/private", get(|| async { "ok" })),
            None,
        )
        .await
        .unwrap();
    let auth = running.state::<AuthSessions>().unwrap();
    let metrics = running.state::<AuthMetrics>().unwrap();
    let token = auth
        .issue_token(AuthPrincipal::new("alice"), LoginOptions::default())
        .await
        .unwrap();
    let request = Request::builder()
        .uri("/private")
        .header(
            "Authorization",
            format!("Bearer {}", token.token.expose_secret()),
        )
        .body(Body::empty())
        .unwrap();

    store.hung.store(true, Ordering::SeqCst);
    let timeouts = UnavailableCause::StoreTimeout.unavailable_total();
    let started = Instant::now();
    let response = tokio::time::timeout(
        kxed_core::testing::EVENT_LIMIT,
        running.http().unwrap().oneshot(request),
    )
    .await
    .expect("a hung AuthStore must not hold the request past operation_timeout")
    .unwrap();
    let elapsed = started.elapsed();
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(response.headers()["retry-after"], "1");
    // 快侧是 1s 的 operation_timeout，慢侧是卡住的存储一直不返回，由 EVENT_LIMIT 兜底。
    let bound = kxed_core::testing::geometric_midpoint(
        Duration::from_secs(1),
        kxed_core::testing::EVENT_LIMIT,
    );
    assert!(elapsed < bound, "{elapsed:?}");
    assert!(UnavailableCause::StoreTimeout.unavailable_total() > timeouts);
    assert_eq!(metrics.decisions_total("user", AuthOutcome::Unavailable), 1);
    assert_eq!(
        metrics.store_timeout_total("user", AuthStoreOrigin::Request),
        1
    );
    assert_eq!(
        metrics.store_timeout_total("user", AuthStoreOrigin::Background),
        0
    );

    assert!(auth.health().await.is_err());
    assert_eq!(
        metrics.store_timeout_total("user", AuthStoreOrigin::Background),
        1
    );
    assert_eq!(
        metrics.store_timeout_total("user", AuthStoreOrigin::Request),
        1
    );
    let text = metrics.render_metrics();
    for line in [
        "kxed_auth_store_timeout_total{guard=\"user\",source=\"request\"} 1\n",
        "kxed_auth_store_timeout_total{guard=\"user\",source=\"background\"} 1\n",
        "# TYPE kxed_auth_renew_failure_total counter\n",
        "# TYPE kxed_auth_store_pool_exhaustion_total counter\n",
    ] {
        assert!(text.contains(line), "{text}");
    }

    store.hung.store(false, Ordering::SeqCst);
    running.shutdown().await.unwrap();
}
