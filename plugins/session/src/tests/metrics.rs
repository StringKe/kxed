use super::support::{counter, oversized_record, record, request};
use crate::{MokaStore, SessionMetrics, SessionPlugin, SessionStoreHandle};
use axum::http::StatusCode;
use axum::routing::get;
use axum::Router;
use kxed_core::testing::PluginHarness;
use serde_json::json;
use time::OffsetDateTime;
use tower::ServiceExt;
use tower_sessions::{Session, SessionStore};

async fn peek(session: Session) -> String {
    format!("{:?}", session.get::<u64>("counter").await.unwrap())
}

#[tokio::test]
async fn capacity_evictions_and_oversized_writes_are_counted() {
    let router = Router::new()
        .route("/", get(counter))
        .route("/oversized", get(oversized_record))
        .route("/peek", get(peek));
    let mut running = PluginHarness::new()
        .config_override("session.memory.max_capacity", 4)
        .config_override("session.max_record_bytes", 256)
        .plugin(SessionPlugin::new())
        .boot_http(router, None)
        .await
        .unwrap();
    let metrics = running.state::<SessionMetrics>().unwrap();
    assert_eq!(
        metrics.render_metrics(),
        SessionMetrics::idle_metrics(),
        "a fresh plugin renders every series at zero"
    );
    let router = running.http().unwrap();
    for _ in 0..64 {
        let response = router.clone().oneshot(request(None)).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
    }
    // moka 在后续读写的维护步骤里才结算淘汰；只读请求推动维护，不再新建 session。
    let peek = format!("id={}", record(OffsetDateTime::now_utc()).id);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while metrics.evicted() < 60 && std::time::Instant::now() < deadline {
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        let mut read = request(Some(&peek));
        *read.uri_mut() = "/peek".parse().unwrap();
        router.clone().oneshot(read).await.unwrap();
    }
    assert_eq!(metrics.evicted(), 60);

    let oversized = axum::extract::Request::builder()
        .uri("/oversized")
        .body(axum::body::Body::empty())
        .unwrap();
    let response = router.oneshot(oversized).await.unwrap();
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(metrics.record_write_rejects(), 1);
    assert_eq!(metrics.record_load_rejects(), 0);
    let text = metrics.render_metrics();
    assert!(text.contains("kxed_session_evicted_total 60\n"), "{text}");
    assert!(
        text.contains("kxed_session_record_reject_total{op=\"write\"} 1\n"),
        "{text}"
    );
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn oversized_records_returned_by_the_backend_are_counted_as_load_rejects() {
    let store = MokaStore::new(Some(8));
    let mut running = PluginHarness::new()
        .config_override("session.max_record_bytes", 256)
        .plugin(SessionPlugin::with_store(store.clone()))
        .boot()
        .await
        .unwrap();
    let metrics = running.state::<SessionMetrics>().unwrap();
    let reader = running.state::<SessionStoreHandle>().unwrap();
    let mut oversized = record(OffsetDateTime::now_utc() + time::Duration::minutes(1));
    oversized
        .data
        .insert("blob".to_string(), json!("x".repeat(512)));
    store.create(&mut oversized).await.unwrap();
    assert!(reader
        .read(&oversized.id.to_string(), "blob")
        .await
        .is_err());
    assert_eq!(metrics.record_load_rejects(), 1);
    assert_eq!(metrics.record_write_rejects(), 0);
    assert_eq!(metrics.evicted(), 0);
    running.shutdown().await.unwrap();
}
