use kxed_core::plugin::PluginManager;
use kxed_core::ConfigLoader;
use kxed_plugin_redis::fred::prelude::{Expiration, KeysInterface, ListInterface};
use kxed_plugin_redis::{RedisPlugin, RedisPool};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

async fn booted() -> PluginManager {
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
    manager
}

/// 同一进程里的用例并发取 key；macOS 的系统时钟只到微秒，单靠时间戳会重名。
fn unique_key(label: &str) -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let next = NEXT.fetch_add(1, Ordering::Relaxed);
    format!(
        "kxed:test:redis-plugin:{label}:{}:{nanos}:{next}",
        std::process::id()
    )
}

#[tokio::test]
#[ignore = "needs KXED_TEST_REDIS_URL from `cargo xtask services env`"]
async fn a_real_server_serves_commands_through_the_plugin_pool() {
    let mut manager = booted().await;
    let pool = manager.app_state().require::<RedisPool>().unwrap();
    let key = unique_key("value");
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

/// 没有订阅的连接上，回复数组的首元素恰好是 `message`、`subscribe` 等 pubsub 前缀时也是普通回复：
/// 按 pubsub 帧吞掉它会让队首命令拿到下一条命令的回复，这条连接此后的回复全部错位。
#[tokio::test]
#[ignore = "needs KXED_TEST_REDIS_URL from `cargo xtask services env`"]
async fn list_values_shaped_like_pubsub_frames_keep_replies_paired() {
    let mut manager = booted().await;
    let pool = manager.app_state().require::<RedisPool>().unwrap();
    let client = pool.clients()[0].clone();
    let marker = unique_key("marker");
    client
        .set::<(), _, _>(&marker, "marker", Some(Expiration::EX(60)), None, false)
        .await
        .unwrap();
    for shape in [
        &["message", "news", "hello"][..],
        &["pmessage", "n*", "news", "hello"],
        &["smessage", "news", "hello"],
        &["subscribe", "news", "1"],
        &["unsubscribe", "news", "0"],
    ] {
        let key = unique_key(shape[0]);
        let _: i64 = client.rpush(&key, shape.to_vec()).await.unwrap();
        let _: bool = client.expire(&key, 60, None).await.unwrap();
        let listed = tokio::time::timeout(
            kxed_core::testing::EVENT_LIMIT,
            client.lrange::<Vec<String>, _>(&key, 0, -1),
        );
        let marked = tokio::time::timeout(
            kxed_core::testing::EVENT_LIMIT,
            client.get::<Option<String>, _>(&marker),
        );
        let (listed, marked) = tokio::join!(listed, marked);
        assert_eq!(
            listed.expect("LRANGE reply was swallowed").unwrap(),
            shape,
            "{shape:?}"
        );
        assert_eq!(
            marked.expect("GET reply never arrived").unwrap().as_deref(),
            Some("marker"),
            "{shape:?}"
        );
        let _: i64 = client.del(&key).await.unwrap();
    }
    let _: i64 = client.del(&marker).await.unwrap();
    manager.shutdown().await.unwrap();
}
