use super::support::{body, counter, oversized_record, record, request};
use crate::session::{MemorySessionStore, Session, SessionMetrics, SessionPlugin, SessionRecords};
use axum::http::header::SET_COOKIE;
use axum::http::StatusCode;
use axum::routing::get;
use axum::Router;
use kxed_core::testing::{PluginHarness, EVENT_LIMIT};
use serde_json::json;
use time::OffsetDateTime;
use tower::ServiceExt;
use tower_sessions::SessionStore;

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
        .config_override("session.memory.max_anonymous_entries", 4)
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
    // 只读未知会话 ID 驱动 moka 结算容量淘汰计数，避免新建额外会话干扰统计。
    let peek = format!("id={}", record(OffsetDateTime::now_utc()).id);
    let deadline = std::time::Instant::now() + EVENT_LIMIT;
    while metrics.anonymous_evict_total() < 60 && std::time::Instant::now() < deadline {
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        let mut read = request(Some(&peek));
        *read.uri_mut() = "/peek".parse().unwrap();
        router.clone().oneshot(read).await.unwrap();
    }
    assert_eq!(metrics.anonymous_evict_total(), 60);
    assert_eq!(metrics.evict_total(), 0);

    let oversized = axum::extract::Request::builder()
        .uri("/oversized")
        .body(axum::body::Body::empty())
        .unwrap();
    let response = router.oneshot(oversized).await.unwrap();
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(metrics.record_write_reject_total(), 1);
    assert_eq!(metrics.record_load_reject_total(), 0);
    let text = metrics.render_metrics();
    for family in [
        "kxed_session_evict_total",
        "kxed_session_anonymous_evict_total",
        "kxed_session_record_reject_total",
        "kxed_session_backend_error_total",
    ] {
        assert!(text.contains(&format!("# HELP {family} ")), "{text}");
    }
    assert!(
        text.contains("kxed_session_anonymous_evict_total 60\n"),
        "{text}"
    );
    assert!(text.contains("kxed_session_evict_total 0\n"), "{text}");
    assert!(
        text.contains("kxed_session_record_reject_total{operation=\"write\"} 1\n"),
        "{text}"
    );
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn oversized_backend_records_are_dropped_and_the_cookie_gets_a_fresh_session() {
    let backend = MemorySessionStore::new(8, 8);
    let store = SessionRecords::new(backend.clone());
    let mut running = PluginHarness::new()
        .config_override("session.max_record_bytes", 256)
        .plugin(SessionPlugin::backend(backend))
        .boot_http(Router::new().route("/", get(counter)), None)
        .await
        .unwrap();
    let metrics = running.state::<SessionMetrics>().unwrap();
    let mut oversized = record(OffsetDateTime::now_utc() + time::Duration::minutes(1));
    oversized
        .data
        .insert("blob".to_string(), json!("x".repeat(512)));
    store.create(&mut oversized).await.unwrap();
    let stale = format!("id={}", oversized.id);
    let response = running
        .http()
        .unwrap()
        .oneshot(request(Some(&stale)))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let set_cookie = response.headers()[SET_COOKIE].to_str().unwrap().to_owned();
    let fresh = set_cookie.split(';').next().unwrap().to_owned();
    assert!(fresh.starts_with("id=") && fresh != stale, "{set_cookie}");
    assert_eq!(body(response.into_body()).await, "0");
    assert!(store.load(&oversized.id).await.unwrap().is_none());
    assert_eq!(metrics.record_load_reject_total(), 1);
    assert_eq!(metrics.record_write_reject_total(), 0);
    assert_eq!(metrics.evict_total(), 0);
    running.shutdown().await.unwrap();
}
