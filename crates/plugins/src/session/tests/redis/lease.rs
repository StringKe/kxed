use crate::redis::fred::prelude::{ClientLike, Value};
use crate::redis::fred::types::{ClusterHash, CustomCommand};
use crate::redis::{RedisPlugin, RedisPool};
use crate::session::store::redis::{RELEASE, RELEASE_SHA1};
use crate::session::{RedisSessionStore, SessionBackend, SessionKey};
use kxed_core::testing::{PluginHarness, UNTESTED_LEASE};
use tower_sessions_core::session::Id;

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
    let store = RedisSessionStore::new(pool.as_ref().clone());
    super::super::lease::lease_contract(&store).await;
    running.shutdown().await.unwrap();
}

fn command(name: &'static str) -> CustomCommand {
    CustomCommand::new_static(name, ClusterHash::Random, false)
}

async fn script(pool: &RedisPool, args: Vec<&str>) -> Value {
    pool.custom(command("SCRIPT"), args).await.unwrap()
}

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

const UNCACHED_SHA1: &str = "0000000000000000000000000000000000000000";

/// 核对预计算 SHA-1 与服务端一致并验证 `EVALSHA` 执行路径，同时通过全零摘要验证 `NOSCRIPT` 自动回退 `EVAL`。
#[tokio::test]
#[ignore = "requires KXED_TEST_SESSION_REDIS_URL pointing to a dedicated Redis or Valkey"]
async fn redis_release_lease_runs_by_sha1_and_falls_back_on_noscript() {
    let url = std::env::var("KXED_TEST_SESSION_REDIS_URL")
        .expect("set KXED_TEST_SESSION_REDIS_URL to a dedicated Redis or Valkey");
    let mut running = PluginHarness::new()
        .config_override("redis.url", url)
        .plugin(RedisPlugin::new())
        .boot()
        .await
        .unwrap();
    let pool = running.state::<RedisPool>().unwrap();
    let store = RedisSessionStore::new(pool.as_ref().clone());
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
