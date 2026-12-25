use super::support::{body, counter, record, request};
use crate::session::{
    MemorySessionStore, Session, SessionMetrics, SessionPlugin, SessionRecords,
    clear_authenticated, is_authenticated, mark_authenticated,
};
use axum::Router;
use axum::http::header::SET_COOKIE;
use axum::response::Response;
use axum::routing::get;
use kxed_core::testing::{EVENT_LIMIT, PluginHarness};
use std::sync::Arc;
use time::OffsetDateTime;
use tower::ServiceExt;
use tower_sessions::SessionStore;

async fn login(session: Session) -> &'static str {
    session.insert("user", "alice").await.unwrap();
    mark_authenticated(&session).await.unwrap();
    "ok"
}

async fn whoami(session: Session) -> String {
    session
        .get::<String>("user")
        .await
        .unwrap()
        .unwrap_or_default()
}

fn cookie(response: &Response) -> String {
    let header = response.headers()[SET_COOKIE].to_str().unwrap();
    header.split(';').next().unwrap().to_owned()
}

fn at(path: &str, cookie: Option<&str>) -> axum::extract::Request {
    let mut request = request(cookie);
    *request.uri_mut() = path.parse().unwrap();
    request
}

/// 未认证请求批量建 session 只能挤占匿名池，已登录用户的 record 不被淘汰。
#[tokio::test]
async fn an_anonymous_flood_does_not_evict_authenticated_sessions() {
    let router = Router::new()
        .route("/", get(counter))
        .route("/login", get(login))
        .route("/whoami", get(whoami));
    let mut running = PluginHarness::new()
        .config_override("session.memory.max_entries", 4)
        .config_override("session.memory.max_anonymous_entries", 4)
        .plugin(SessionPlugin::new())
        .boot_http(router, None)
        .await
        .unwrap();
    let metrics = running.state::<SessionMetrics>().unwrap();
    let http = running.http().unwrap();
    let signed_in = http.clone().oneshot(at("/login", None)).await.unwrap();
    let alice = cookie(&signed_in);
    for _ in 0..64 {
        http.clone().oneshot(request(None)).await.unwrap();
    }
    let unknown = format!("id={}", record(OffsetDateTime::now_utc()).id);
    let deadline = std::time::Instant::now() + EVENT_LIMIT;
    while metrics.anonymous_evict_total() < 60 && std::time::Instant::now() < deadline {
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        http.clone()
            .oneshot(at("/whoami", Some(&unknown)))
            .await
            .unwrap();
    }
    assert_eq!(metrics.anonymous_evict_total(), 60);
    assert_eq!(metrics.evict_total(), 0);
    let response = http.oneshot(at("/whoami", Some(&alice))).await.unwrap();
    assert_eq!(body(response.into_body()).await, "alice");
    assert!(
        metrics
            .render_metrics()
            .contains("kxed_session_anonymous_evict_total 60\n")
    );
    running.shutdown().await.unwrap();
}

/// 匿名 record 的存活上限短于 cookie expiry；带登录标记的 record 不受它约束。
#[tokio::test]
async fn anonymous_records_expire_after_the_anonymous_ttl() {
    let router = Router::new()
        .route("/", get(counter))
        .route("/login", get(login))
        .route("/whoami", get(whoami));
    let mut running = PluginHarness::new()
        .config_override("session.anonymous.ttl", "1s")
        .plugin(SessionPlugin::new())
        .boot_http(router, None)
        .await
        .unwrap();
    let http = running.http().unwrap();
    let anonymous = http.clone().oneshot(request(None)).await.unwrap();
    let visitor = cookie(&anonymous);
    let signed_in = http.clone().oneshot(at("/login", None)).await.unwrap();
    let alice = cookie(&signed_in);
    tokio::time::sleep(std::time::Duration::from_millis(2_100)).await;
    let again = http.clone().oneshot(request(Some(&visitor))).await.unwrap();
    assert_eq!(body(again.into_body()).await, "0");
    let response = http.oneshot(at("/whoami", Some(&alice))).await.unwrap();
    assert_eq!(body(response.into_body()).await, "alice");
    running.shutdown().await.unwrap();
}

/// 标记随 session 数据保存；清除后同一 id 回到匿名池并重新受匿名上限约束。
#[tokio::test]
async fn the_mark_moves_a_record_between_pools() {
    let backend = MemorySessionStore::new(1, 1);
    let store = Arc::new(SessionRecords::new(backend.clone()));
    let session = Session::new(None, store.clone(), None);
    session.insert("user", "alice").await.unwrap();
    mark_authenticated(&session).await.unwrap();
    session.save().await.unwrap();
    assert!(is_authenticated(&session).await.unwrap());
    let flood = Session::new(None, store.clone(), None);
    flood.insert("csrf", "t").await.unwrap();
    flood.save().await.unwrap();
    let reopened = Session::new(session.id(), store.clone(), None);
    assert_eq!(
        reopened.get::<String>("user").await.unwrap().as_deref(),
        Some("alice")
    );

    clear_authenticated(&reopened).await.unwrap();
    reopened.save().await.unwrap();
    assert!(!is_authenticated(&reopened).await.unwrap());
    for _ in 0..16 {
        let next = Session::new(None, store.clone(), None);
        next.insert("csrf", "t").await.unwrap();
        next.save().await.unwrap();
    }
    // 只读未知 id 推动 moka 维护，读目标 id 会刷新它的 LRU 位置。
    let unknown = record(OffsetDateTime::now_utc()).id;
    let deadline = std::time::Instant::now() + EVENT_LIMIT;
    while backend.anonymous_evict_total() < 17 && std::time::Instant::now() < deadline {
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        SessionStore::load(store.as_ref(), &unknown).await.unwrap();
    }
    assert_eq!(backend.anonymous_evict_total(), 17);
    let id = session.id().unwrap();
    assert!(
        SessionStore::load(store.as_ref(), &id)
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(backend.evict_total(), 0);
}
