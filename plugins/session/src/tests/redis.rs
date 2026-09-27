use crate::{Session, SessionMetrics, SessionPlugin, SessionStoreHandle};
use axum::body::Body;
use axum::extract::Request;
use axum::http::header::{COOKIE, SET_COOKIE};
use axum::http::StatusCode;
use axum::response::Response;
use axum::routing::get;
use axum::Router;
use http_body_util::BodyExt;
use kxed_core::testing::PluginHarness;
use kxed_plugin_redis::fred::prelude::{Expiration, KeysInterface};
use kxed_plugin_redis::{RedisPlugin, RedisPool};
use serde_json::json;
use tower::ServiceExt;
use tower_sessions::session::Id;

#[tokio::test]
async fn redis_sessions_require_the_shared_redis_plugin() {
    let error = PluginHarness::new()
        .plugin(SessionPlugin::redis())
        .boot()
        .await
        .err()
        .expect("missing Redis capability must fail")
        .to_string();
    assert!(error.contains("RedisCapability"), "{error}");
}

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

/// 经官方 Redis pool 签发、读回并限界 session；只写本用例新建的 session 键，键随 session 到期。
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
        .config_override("session.anonymous.ttl_seconds", 60)
        .plugin(RedisPlugin::new())
        .plugin(SessionPlugin::redis())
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

    let (_, id) = cookie.split_once('=').unwrap();
    let reader = running.state::<SessionStoreHandle>().unwrap();
    assert_eq!(reader.read(id, "counter").await.unwrap(), Some(json!(2)));

    let rejected = http
        .oneshot(request("/oversized", Some(&cookie)))
        .await
        .unwrap();
    assert_eq!(rejected.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert!(rejected.headers().get(SET_COOKIE).is_none());
    assert_eq!(reader.read(id, "counter").await.unwrap(), Some(json!(2)));

    let pool = running.state::<RedisPool>().unwrap();
    let ttl: i64 = pool.ttl(format!("kxed:session:{id}")).await.unwrap();
    assert!((1..=60).contains(&ttl), "anonymous ttl {ttl}");
    running.shutdown().await.unwrap();
}

/// Redis 里超限的原始值只按 `GETRANGE` 前缀判定，不整条读入也不解码；该 key 被删除，cookie 换发新 session。
#[tokio::test]
#[ignore = "requires KXED_TEST_SESSION_REDIS_URL pointing to a dedicated Redis or Valkey"]
async fn oversized_redis_values_are_rejected_by_raw_length() {
    let url = std::env::var("KXED_TEST_SESSION_REDIS_URL")
        .expect("set KXED_TEST_SESSION_REDIS_URL to a dedicated Redis or Valkey");
    let mut running = PluginHarness::new()
        .config_override("redis.url", url)
        .config_override("session.max_record_bytes", 256)
        .plugin(RedisPlugin::new())
        .plugin(SessionPlugin::redis())
        .boot_http(Router::new().route("/", get(counter)), None)
        .await
        .unwrap();
    let pool = running.state::<RedisPool>().unwrap();
    let metrics = running.state::<SessionMetrics>().unwrap();
    let id = Id::default();
    let key = format!("kxed:session:{id}");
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
    assert_eq!(metrics.record_load_rejects(), 1);
    running.shutdown().await.unwrap();
}
