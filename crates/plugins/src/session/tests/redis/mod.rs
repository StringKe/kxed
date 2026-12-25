mod lease;

use crate::redis::fred::prelude::{Expiration, KeysInterface};
use crate::redis::{RedisPlugin, RedisPool};
use crate::session::{
    Session, SessionBackendOperation, SessionKey, SessionMetrics, SessionPlugin, SessionReader,
};
use axum::Router;
use axum::body::Body;
use axum::extract::Request;
use axum::http::StatusCode;
use axum::http::header::{COOKIE, SET_COOKIE};
use axum::response::Response;
use axum::routing::get;
use http_body_util::BodyExt;
use kxed_core::testing::PluginHarness;
use serde_json::json;
use std::sync::{Arc, OnceLock};
use tower::ServiceExt;
use tower_sessions::session::Id;

async fn counter(session: Session) -> String {
    let value = session.get::<u64>("counter").await.unwrap().unwrap_or(0);
    session.insert("counter", value + 1).await.unwrap();
    value.to_string()
}

async fn oversized(session: Session) -> &'static str {
    session.insert("blob", "x".repeat(512)).await.unwrap();
    "stored"
}

fn request(path: &str, cookie: Option<&str>) -> Request {
    let mut builder = Request::builder().uri(path);
    if let Some(cookie) = cookie {
        builder = builder.header(COOKIE, cookie);
    }
    builder.body(Body::empty()).unwrap()
}

async fn body(response: Response) -> String {
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    String::from_utf8(bytes.to_vec()).unwrap()
}

#[tokio::test]
#[ignore = "requires KXED_TEST_SESSION_REDIS_URL pointing to a dedicated Redis or Valkey"]
async fn redis_sessions_keep_a_persistent_lifetime() {
    let url = std::env::var("KXED_TEST_SESSION_REDIS_URL")
        .expect("set KXED_TEST_SESSION_REDIS_URL to a dedicated Redis or Valkey");
    super::keys::keeps_persistent_lifetime(|| {
        PluginHarness::new()
            .config_override("redis.url", url.clone())
            .plugin(RedisPlugin::new())
            .config_override("session.backend", "redis")
            .plugin(SessionPlugin::new())
    })
    .await;
}

#[tokio::test]
#[ignore = "requires KXED_TEST_SESSION_REDIS_URL pointing to a dedicated Redis or Valkey"]
async fn redis_sessions_round_trip_through_the_shared_pool() {
    let url = std::env::var("KXED_TEST_SESSION_REDIS_URL")
        .expect("set KXED_TEST_SESSION_REDIS_URL to a dedicated Redis or Valkey");
    let router = Router::new()
        .route("/", get(counter))
        .route("/oversized", get(oversized));
    let mut running = PluginHarness::new()
        .config_override("redis.url", url)
        .config_override("session.max_record_bytes", 256)
        .config_override("session.anonymous.ttl", "60s")
        .plugin(RedisPlugin::new())
        .config_override("session.backend", "redis")
        .plugin(SessionPlugin::new())
        .boot_http(router, None)
        .await
        .unwrap();
    let http = running.http().unwrap();

    let first = http.clone().oneshot(request("/", None)).await.unwrap();
    let set_cookie = first.headers()[SET_COOKIE].to_str().unwrap().to_owned();
    let cookie = set_cookie.split(';').next().unwrap().to_owned();
    assert_eq!(body(first).await, "0");
    let second = http
        .clone()
        .oneshot(request("/", Some(&cookie)))
        .await
        .unwrap();
    assert_eq!(body(second).await, "1");

    let id: Id = cookie.split_once('=').unwrap().1.parse().unwrap();
    let key = SessionKey::of(&id);
    let reader = running.state::<SessionReader>().unwrap();
    assert_eq!(reader.read(key, "counter").await.unwrap(), Some(json!(2)));

    let rejected = http
        .oneshot(request("/oversized", Some(&cookie)))
        .await
        .unwrap();
    assert_eq!(rejected.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert!(rejected.headers().get(SET_COOKIE).is_none());
    assert_eq!(reader.read(key, "counter").await.unwrap(), Some(json!(2)));

    // 键名仅存储摘要且记录值不含原始会话 ID，同时受匿名存活期限约束。
    let pool = running.state::<RedisPool>().unwrap();
    let raw: i64 = pool.exists(format!("kxed:session:{{{id}}}")).await.unwrap();
    assert_eq!(raw, 0);
    let ttl: i64 = pool.ttl(format!("kxed:session:{{{key}}}")).await.unwrap();
    assert!((1..=60).contains(&ttl), "anonymous ttl {ttl}");
    let stored: Vec<u8> = pool.get(format!("kxed:session:{{{key}}}")).await.unwrap();
    assert!(!String::from_utf8_lossy(&stored).contains(&id.to_string()));
    running.shutdown().await.unwrap();
}

/// Redis 中的超限原始值通过 `GETRANGE` 前缀长度即被拦截删除，并为客户端换发新会话。
#[tokio::test]
#[ignore = "requires KXED_TEST_SESSION_REDIS_URL pointing to a dedicated Redis or Valkey"]
async fn oversized_redis_values_are_rejected_by_raw_length() {
    let url = std::env::var("KXED_TEST_SESSION_REDIS_URL")
        .expect("set KXED_TEST_SESSION_REDIS_URL to a dedicated Redis or Valkey");
    let mut running = PluginHarness::new()
        .config_override("redis.url", url)
        .config_override("session.max_record_bytes", 256)
        .plugin(RedisPlugin::new())
        .config_override("session.backend", "redis")
        .plugin(SessionPlugin::new())
        .boot_http(Router::new().route("/", get(counter)), None)
        .await
        .unwrap();
    let pool = running.state::<RedisPool>().unwrap();
    let metrics = running.state::<SessionMetrics>().unwrap();
    let id = Id::default();
    let key = format!("kxed:session:{{{}}}", SessionKey::of(&id));
    let _: () = pool
        .set(
            key.as_str(),
            vec![0xff_u8; 65_536].as_slice(),
            Some(Expiration::EX(60)),
            None,
            false,
        )
        .await
        .unwrap();
    let cookie = format!("id={id}");
    let response = running
        .http()
        .unwrap()
        .oneshot(request("/", Some(&cookie)))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(body(response).await, "0");
    let exists: i64 = pool.exists(key.as_str()).await.unwrap();
    assert_eq!(exists, 0);
    assert_eq!(metrics.record_load_reject_total(), 1);
    running.shutdown().await.unwrap();
}

/// 读取后会话键被并发登出删除时，晚到的 `SET XX` 静默忽略且不恢复已删除的会话。
#[tokio::test]
#[ignore = "requires KXED_TEST_SESSION_REDIS_URL pointing to a dedicated Redis or Valkey"]
async fn redis_save_after_concurrent_delete_does_not_restore_the_session() {
    let url = std::env::var("KXED_TEST_SESSION_REDIS_URL")
        .expect("set KXED_TEST_SESSION_REDIS_URL to a dedicated Redis or Valkey");
    let slot: Arc<OnceLock<Arc<RedisPool>>> = Arc::default();
    let handler_slot = slot.clone();
    let delete_then_save = move |session: Session| {
        let slot = handler_slot.clone();
        async move {
            let value = session.get::<u64>("counter").await.unwrap().unwrap_or(0);
            let id = session.id().unwrap();
            let _: () = slot
                .get()
                .unwrap()
                .del(format!("kxed:session:{{{}}}", SessionKey::of(&id)))
                .await
                .unwrap();
            session.insert("counter", value + 1).await.unwrap();
            value.to_string()
        }
    };
    let router = Router::new()
        .route("/", get(counter))
        .route("/logout-race", get(delete_then_save));
    let mut running = PluginHarness::new()
        .config_override("redis.url", url)
        .config_override("session.anonymous.ttl", "60s")
        .plugin(RedisPlugin::new())
        .config_override("session.backend", "redis")
        .plugin(SessionPlugin::new())
        .boot_http(router, None)
        .await
        .unwrap();
    let pool = running.state::<RedisPool>().unwrap();
    slot.set(pool.clone()).unwrap();
    let metrics = running.state::<SessionMetrics>().unwrap();
    let http = running.http().unwrap();

    let first = http.clone().oneshot(request("/", None)).await.unwrap();
    let set_cookie = first.headers()[SET_COOKIE].to_str().unwrap().to_owned();
    let cookie = set_cookie.split(';').next().unwrap().to_owned();
    let id: Id = cookie.split_once('=').unwrap().1.parse().unwrap();
    let key = format!("kxed:session:{{{}}}", SessionKey::of(&id));

    let raced = http
        .oneshot(request("/logout-race", Some(&cookie)))
        .await
        .unwrap();
    assert_eq!(raced.status(), StatusCode::OK);
    assert_eq!(body(raced).await, "1");
    let exists: i64 = pool.exists(key.as_str()).await.unwrap();
    assert_eq!(exists, 0);
    assert_eq!(
        metrics.backend_error_total(SessionBackendOperation::Save),
        0
    );
    running.shutdown().await.unwrap();
}

#[tokio::test]
#[ignore = "requires KXED_TEST_SESSION_REDIS_URL pointing to a dedicated Redis or Valkey"]
async fn redis_count_scans_every_page() {
    let url = std::env::var("KXED_TEST_SESSION_REDIS_URL")
        .expect("set KXED_TEST_SESSION_REDIS_URL to a dedicated Redis or Valkey");
    let mut running = PluginHarness::new()
        .config_override("redis.url", url)
        .plugin(RedisPlugin::new())
        .config_override("session.backend", "redis")
        .plugin(SessionPlugin::new())
        .boot()
        .await
        .unwrap();
    let pool = running.state::<RedisPool>().unwrap();
    let ids: Vec<Id> = (0..1_500).map(|_| Id::default()).collect();
    for id in &ids {
        let _: Option<String> = pool
            .set(
                format!("kxed:session:{{{id}}}"),
                "{}",
                Some(Expiration::EX(300)),
                None,
                false,
            )
            .await
            .unwrap();
    }
    let store = running.state::<SessionReader>().unwrap();
    assert_eq!(store.backend(), "RedisSessionStore");
    let counted = store.count().await.unwrap().unwrap();
    assert!(counted >= ids.len() as u64, "{counted}");
    for id in &ids {
        let _: () = pool.del(format!("kxed:session:{{{id}}}")).await.unwrap();
    }
    running.shutdown().await.unwrap();
}
