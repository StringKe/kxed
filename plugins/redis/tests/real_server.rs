use kxed_core::plugin::PluginManager;
use kxed_core::ConfigLoader;
use kxed_plugin_redis::fred::prelude::{Expiration, KeysInterface};
use kxed_plugin_redis::{RedisPlugin, RedisPool};
use std::time::{SystemTime, UNIX_EPOCH};

#[tokio::test]
#[ignore = "needs KXED_TEST_REDIS_URL from `cargo xtask services env`"]
async fn a_real_server_serves_commands_through_the_plugin_pool() {
    let url = std::env::var("KXED_TEST_REDIS_URL").expect("KXED_TEST_REDIS_URL is required");
    let repository = ConfigLoader::testing()
        .with_override("redis.url", url)
        .unwrap()
        .load()
        .unwrap();
    let mut manager = PluginManager::new();
    manager.provide_framework_state(repository).unwrap();
    manager.register(RedisPlugin::new()).unwrap();
    manager.boot().await.unwrap();
    assert!(manager.readiness().is_ready());

    let pool = manager.app_state().require::<RedisPool>().unwrap();
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let key = format!("kxed:test:redis-plugin:{}:{nanos}", std::process::id());
    pool.set::<(), _, _>(&key, "value", Some(Expiration::EX(60)), None, false)
        .await
        .unwrap();
    let read: Option<String> = pool.get(&key).await.unwrap();
    assert_eq!(read.as_deref(), Some("value"));
    let deleted: i64 = pool.del(&key).await.unwrap();
    assert_eq!(deleted, 1);
    let gone: Option<String> = pool.get(&key).await.unwrap();
    assert_eq!(gone, None);

    manager.shutdown().await.unwrap();
}
