//! `cache.backend = "redis"` 在真实 Redis Cluster 与 Sentinel 上的共享读写与主节点故障切换；拓扑由仓库根 `compose.yaml` 的 `redis-cluster`、`redis-sentinel` profile 提供，两个独立启动的 harness 代表两个进程。

#![cfg(feature = "cache-redis")]

mod cluster;
#[path = "../../common/redis_topology/mod.rs"]
mod redis_topology;
mod sentinel;

use kxed_core::testing::{
    geometric_midpoint, PluginHarness, RunningPluginHarness, EVENT_LIMIT, STORAGE_SETTLE,
};
use kxed_plugins::cache::{Cache, CacheError, CachePlugin};
use kxed_plugins::redis::RedisPlugin;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// 与下面写进配置的 `redis.command_timeout` 一致，用来给故障期间的 `Unavailable` 定上界。
const COMMAND_TIMEOUT: Duration = Duration::from_millis(500);
const WINDOW: Duration = Duration::from_secs(60);

async fn process(url: &str, prefix: &str) -> (RunningPluginHarness, Arc<Cache>) {
    let running = PluginHarness::new()
        .config_override("redis.url", url)
        .config_override("redis.command_timeout", "500ms")
        .config_override("redis.reconnect_initial_backoff", "10ms")
        .config_override("redis.reconnect_max_backoff", "50ms")
        .config_override("cache.backend", "redis")
        .config_override("cache.redis.prefix", prefix)
        .config_override("cache.redis.generation_refresh_interval", "200ms")
        .plugin(RedisPlugin::new())
        .plugin(CachePlugin::new())
        .boot()
        .await
        .unwrap();
    let cache = running.state::<Cache>().unwrap();
    (running, cache)
}

/// 每次运行换一个前缀，generation 从 0 开始，上一轮留下的 key 不影响本轮。
fn prefix(name: &str) -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    format!("topo-{name}-{}-{nanos}", std::process::id())
}

/// README「Redis 后端」写明的 key 格式：generation key 与值 key 不带 hash tag，各自按 key 分 slot。
fn generation_key(prefix: &str) -> String {
    format!("kxed:cache:{prefix}:gen")
}

fn value_key(prefix: &str, generation: i64, key: &str) -> String {
    format!("kxed:cache:{prefix}:{generation}:{key}")
}

async fn until_async(what: &str, mut ready: impl AsyncFnMut() -> bool) {
    tokio::time::timeout(STORAGE_SETTLE, async {
        while !ready().await {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("{what} did not settle within STORAGE_SETTLE"));
}

/// 一个进程的写入、计数、条件写与 `invalidate_all` 对另一个进程可见；`increment` 的 `MULTI` 只涉及一个 key。
async fn shares_values_and_invalidations(a: &Cache, b: &Cache, key: &str) {
    a.insert(key, &b"alice"[..]).await.unwrap();
    assert_eq!(b.get(key).await.unwrap().as_deref(), Some(&b"alice"[..]));

    let counter = format!("{key}:count");
    assert_eq!(a.increment(counter.as_str(), 1, WINDOW).await, Ok(1));
    assert_eq!(b.increment(counter.as_str(), 2, WINDOW).await, Ok(3));
    let lease = format!("{key}:lease");
    assert_eq!(
        a.insert_if_absent(lease.as_str(), &b"a"[..], WINDOW).await,
        Ok(true)
    );
    assert_eq!(
        b.insert_if_absent(lease.as_str(), &b"b"[..], WINDOW).await,
        Ok(false)
    );

    a.invalidate_all().await.unwrap();
    assert!(
        a.get(key).await.unwrap().is_none(),
        "the invalidating process sees it at once"
    );
    until_async("the other process to see the new generation", async || {
        b.get(key).await.unwrap().is_none()
    })
    .await;
    b.insert(key, &b"bob"[..]).await.unwrap();
    assert_eq!(a.get(key).await.unwrap().as_deref(), Some(&b"bob"[..]));
}

/// 两个进程与整个拓扑分区期间，写入与读取都在 `command_timeout` 量级内返回 `Unavailable`；分区解除后不重启，一个进程写入、另一个进程读回。
async fn rides_out_partition(
    a: &Cache,
    b: &Cache,
    key: &str,
    partition: redis_topology::Partition,
) {
    let bound = geometric_midpoint(COMMAND_TIMEOUT, EVENT_LIMIT);
    for _ in 0..3 {
        let sent = Instant::now();
        assert_eq!(
            a.insert(key, &b"during"[..]).await,
            Err(CacheError::Unavailable)
        );
        assert_eq!(b.get(key).await, Err(CacheError::Unavailable));
        let took = sent.elapsed();
        assert!(
            took <= bound,
            "a cache call pair took {took:?}, above {bound:?}"
        );
    }
    partition.heal().await;
    recovers(a, b, key, 3).await;
}

/// 主节点被 kill 后，每次调用要么成功，要么在 `command_timeout` 量级内返回 `Unavailable`；故障切换完成后一个进程写入、另一个进程读回。主从复制是异步的，切换前的写入不作断言。
async fn rides_out_failover(a: &Cache, b: &Cache, key: &str) {
    recovers(a, b, key, 0).await;
}

/// 反复写入与读回，直到累计见过 `Unavailable` 且另一个进程读回本轮写入的值。
async fn recovers(a: &Cache, b: &Cache, key: &str, mut unavailable: u32) {
    let bound = geometric_midpoint(COMMAND_TIMEOUT, EVENT_LIMIT);
    let started = Instant::now();
    let recovered = tokio::time::timeout(EVENT_LIMIT, async {
        for round in 0_u64.. {
            let value = format!("after-{round}");
            let sent = Instant::now();
            let written = a.insert(key, value.as_bytes()).await;
            let read = match written {
                Ok(()) => Some(b.get(key).await),
                Err(error) => {
                    assert_eq!(error, CacheError::Unavailable, "insert during failover");
                    None
                }
            };
            let took = sent.elapsed();
            assert!(
                took <= bound,
                "a cache call pair took {took:?}, above {bound:?}"
            );
            match read {
                Some(Ok(Some(found))) if &*found == value.as_bytes() && unavailable > 0 => return,
                Some(Ok(_)) => {}
                Some(Err(error)) => {
                    assert_eq!(error, CacheError::Unavailable, "get during failover");
                    unavailable += 1;
                }
                None => unavailable += 1,
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    assert!(
        recovered.is_ok(),
        "a write on one process must be read back on the other within EVENT_LIMIT after at least one Unavailable; saw {unavailable}"
    );
    println!(
        "{key}: {unavailable} Unavailable calls, shared reads and writes back after {:?}",
        started.elapsed()
    );
}
