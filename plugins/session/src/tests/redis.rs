use crate::{
    Session, SessionBackendOperation, SessionKey, SessionMetrics, SessionPlugin, SessionReader,
};
use axum::body::Body;
use axum::extract::Request;
use axum::http::header::{COOKIE, SET_COOKIE};
use axum::http::StatusCode;
use axum::response::Response;
use axum::routing::get;
use axum::Router;
use http_body_util::BodyExt;
use kxed_core::testing::PluginHarness;
use kxed_plugin_redis::fred::prelude::{ClientLike, Expiration, KeysInterface, Value};
use kxed_plugin_redis::fred::types::{ClusterHash, CustomCommand};
use kxed_plugin_redis::{RedisPlugin, RedisPool};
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

/// 「记住我」的持久期限经 Redis store 往返后仍在；只写本用例新建的 session 键，键随 session 到期。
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

    // 键名只带摘要：按 cookie 原值拼的键不存在，按摘要拼的键带匿名期限。
    let pool = running.state::<RedisPool>().unwrap();
    let raw: i64 = pool.exists(format!("kxed:session:{id}")).await.unwrap();
    assert_eq!(raw, 0);
    let ttl: i64 = pool.ttl(format!("kxed:session:{key}")).await.unwrap();
    assert!((1..=60).contains(&ttl), "anonymous ttl {ttl}");
    let stored: Vec<u8> = pool.get(format!("kxed:session:{key}")).await.unwrap();
    assert!(!String::from_utf8_lossy(&stored).contains(&id.to_string()));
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
        .config_override("session.backend", "redis")
        .plugin(SessionPlugin::new())
        .boot_http(Router::new().route("/", get(counter)), None)
        .await
        .unwrap();
    let pool = running.state::<RedisPool>().unwrap();
    let metrics = running.state::<SessionMetrics>().unwrap();
    let id = Id::default();
    let key = format!("kxed:session:{}", SessionKey::of(&id));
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

/// 读取后 key 被并发 logout 删除，本请求晚到的 `SET XX` 回 nil：请求照常成功，key 不被恢复。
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
                .del(format!("kxed:session:{}", SessionKey::of(&id)))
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
    let key = format!("kxed:session:{}", SessionKey::of(&id));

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

/// `session stat` 的 SCAN 计数翻完全部游标：比一页还多的本用例键都计入；同库的其他用例只会让计数更大。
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
                format!("kxed:session:{id}"),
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
        let _: () = pool.del(format!("kxed:session:{id}")).await.unwrap();
    }
    running.shutdown().await.unwrap();
}

/// 租约键 `kxed:session_lease:*` 用 `SET NX PX` 占用、比对 owner 后删除；只写本用例新建的键，键随租约到期。
#[tokio::test]
#[ignore = "requires KXED_TEST_SESSION_REDIS_URL pointing to a dedicated Redis or Valkey"]
async fn redis_store_session_block_lease_contract() {
    let url = std::env::var("KXED_TEST_SESSION_REDIS_URL")
        .expect("set KXED_TEST_SESSION_REDIS_URL to a dedicated Redis or Valkey");
    let mut running = PluginHarness::new()
        .config_override("redis.url", url)
        .plugin(RedisPlugin::new())
        .boot()
        .await
        .unwrap();
    let pool = running.state::<RedisPool>().unwrap();
    let store = crate::RedisSessionStore::new(pool.as_ref().clone());
    super::lease::lease_contract(&store).await;
    running.shutdown().await.unwrap();
}

fn command(name: &'static str) -> CustomCommand {
    CustomCommand::new_static(name, ClusterHash::Random, false)
}

async fn script(pool: &RedisPool, args: Vec<&str>) -> Value {
    pool.custom(command("SCRIPT"), args).await.unwrap()
}

/// 服务端执行过的 `command`（小写，如 `evalsha`）次数；同库并发用例只会让它更大。
async fn calls(pool: &RedisPool, command_name: &str) -> u64 {
    let info: String = pool
        .custom(command("INFO"), vec!["commandstats"])
        .await
        .unwrap();
    let prefix = format!("cmdstat_{command_name}:calls=");
    info.lines()
        .find_map(|line| line.strip_prefix(prefix.as_str()))
        .map_or(0, |rest| rest.split(',').next().unwrap().parse().unwrap())
}

/// 没有脚本的 SHA-1 恰为全零，`EVALSHA` 必得 `NOSCRIPT`。
const UNCACHED_SHA1: &str = "0000000000000000000000000000000000000000";

/// 写死的 SHA-1 与服务端一致，释放按 `EVALSHA` 执行；服务端没缓存这个 SHA-1 时释放回退 `EVAL`，租约键确实删掉。
/// 不用 `SCRIPT FLUSH` 制造 `NOSCRIPT`：它清空的是整个实例的脚本缓存，同实例上的其他用户会收到 `NOSCRIPT`。
#[tokio::test]
#[ignore = "requires KXED_TEST_SESSION_REDIS_URL pointing to a dedicated Redis or Valkey"]
async fn redis_release_lease_runs_by_sha1_and_falls_back_on_noscript() {
    use crate::redis::{RELEASE, RELEASE_SHA1};
    use crate::SessionBackend;
    use kxed_core::testing::UNTESTED_LEASE;
    let url = std::env::var("KXED_TEST_SESSION_REDIS_URL")
        .expect("set KXED_TEST_SESSION_REDIS_URL to a dedicated Redis or Valkey");
    let mut running = PluginHarness::new()
        .config_override("redis.url", url)
        .plugin(RedisPlugin::new())
        .boot()
        .await
        .unwrap();
    let pool = running.state::<RedisPool>().unwrap();
    let store = crate::RedisSessionStore::new(pool.as_ref().clone());
    let loaded = script(&pool, vec!["LOAD", RELEASE]).await;
    assert_eq!(loaded.as_str().as_deref(), Some(RELEASE_SHA1));
    let key = SessionKey::of(&Id::default());

    assert!(store.try_lease(key, 1, UNTESTED_LEASE).await.unwrap());
    let before = calls(&pool, "evalsha").await;
    store.release_lease(key, 1).await.unwrap();
    assert!(
        calls(&pool, "evalsha").await > before,
        "release ran EVALSHA"
    );
    assert!(store.try_lease(key, 2, UNTESTED_LEASE).await.unwrap());

    let uncached = script(&pool, vec!["EXISTS", UNCACHED_SHA1]).await;
    assert_eq!(uncached.into_array(), [Value::Integer(0)]);
    let before = calls(&pool, "eval").await;
    store.release_by(UNCACHED_SHA1, key, 2).await.unwrap();
    assert!(
        calls(&pool, "eval").await > before,
        "NOSCRIPT fell back to EVAL"
    );
    assert!(store.try_lease(key, 3, UNTESTED_LEASE).await.unwrap());
    store.release_lease(key, 3).await.unwrap();
    running.shutdown().await.unwrap();
}
