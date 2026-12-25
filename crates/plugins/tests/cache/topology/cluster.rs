use super::redis_topology::{Partition, docker, env, owner, password, rejoin_cluster};
use super::{
    WINDOW, generation_key, prefix, process, rides_out_failover, rides_out_partition,
    shares_values_and_invalidations, value_key,
};
use kxed_plugins::cache::CacheError;
use kxed_plugins::redis::RedisPool;
use kxed_plugins::redis::fred::prelude::KeysInterface;
use std::time::Duration;

const URL: &str = "KXED_TEST_REDIS_CLUSTER_URL";
const CONTAINER_PREFIX: &str = "KXED_TEST_REDIS_CLUSTER_CONTAINER_PREFIX";

/// 找一个值 key 与 generation key 不在同一个主节点上的业务 key：读写都要先经 generation 再落到另一个节点。
fn key_off_the_generation_primary(pool: &RedisPool, prefix: &str) -> String {
    let generation = owner(pool, &generation_key(prefix));
    (0..)
        .map(|index| format!("user:{index}"))
        .find(|key| owner(pool, &value_key(prefix, 0, key)) != generation)
        .unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs KXED_TEST_REDIS_CLUSTER_URL and the redis-cluster compose profile"]
async fn generation_and_value_keys_on_different_primaries_share_reads_and_invalidations() {
    let url = env(URL);
    let prefix = prefix("cluster-share");
    let (mut first, a) = process(&url, &prefix).await;
    let (mut second, b) = process(&url, &prefix).await;
    let pool = first.require_state::<RedisPool>().unwrap();
    let key = key_off_the_generation_primary(&pool, &prefix);
    shares_values_and_invalidations(&a, &b, &key).await;
    let generation: Option<i64> = pool.get(generation_key(&prefix)).await.unwrap();
    assert_eq!(
        generation,
        Some(1),
        "invalidate_all increments the generation once"
    );
    first.shutdown().await.unwrap();
    second.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs KXED_TEST_REDIS_CLUSTER_URL, KXED_TEST_REDIS_CLUSTER_CONTAINER_PREFIX and the redis-cluster compose profile"]
async fn a_partition_from_the_cluster_keeps_cache_calls_bounded_then_recovers() {
    let url = env(URL);
    let prefix = prefix("cluster-partition");
    let (mut first, a) = process(&url, &prefix).await;
    let (mut second, b) = process(&url, &prefix).await;
    let pool = first.require_state::<RedisPool>().unwrap();
    let key = key_off_the_generation_primary(&pool, &prefix);
    a.insert(key.as_str(), &b"before"[..]).await.unwrap();
    assert!(b.get(&key).await.unwrap().is_some());
    let partition = Partition::start(&env(CONTAINER_PREFIX), password(&url));
    rides_out_partition(&a, &b, &key, partition).await;
    first.shutdown().await.unwrap();
    second.shutdown().await.unwrap();
}

/// kill generation key 所在的主节点：缓存的 generation 过期后每次调用都要先读它，故障在两个进程上都可见。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs KXED_TEST_REDIS_CLUSTER_URL, KXED_TEST_REDIS_CLUSTER_CONTAINER_PREFIX and the redis-cluster compose profile"]
async fn a_primary_failover_keeps_cache_calls_bounded_then_recovers() {
    let url = env(URL);
    let prefix = prefix("cluster-failover");
    let (mut first, a) = process(&url, &prefix).await;
    let (mut second, b) = process(&url, &prefix).await;
    let pool = first.require_state::<RedisPool>().unwrap();
    let key = key_off_the_generation_primary(&pool, &prefix);
    a.insert(key.as_str(), &b"before"[..]).await.unwrap();
    assert!(b.get(&key).await.unwrap().is_some());

    let primary = owner(&pool, &generation_key(&prefix));
    let container = format!("{}{}", env(CONTAINER_PREFIX), primary.port);
    docker(&["kill", &container]);
    rides_out_failover(&a, &b, &key).await;
    rejoin_cluster(&container, primary.port, password(&url)).await;
    first.shutdown().await.unwrap();
    second.shutdown().await.unwrap();
}

/// 覆盖 `increment`（含 64 位边界与溢出）、`compare_and_swap`、`touch`、`lock`/`renew` 与 `sorted_*` 在 Redis Cluster 多主节点上的共享行为。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs KXED_TEST_REDIS_CLUSTER_URL and the redis-cluster compose profile"]
async fn cluster_supports_increment_cas_touch_lock_and_sorted_across_primaries() {
    let url = env(URL);
    let prefix = prefix("cluster-primitives");
    let (mut first, a) = process(&url, &prefix).await;
    let (mut second, b) = process(&url, &prefix).await;
    let pool = first.require_state::<RedisPool>().unwrap();
    let key = key_off_the_generation_primary(&pool, &prefix);

    let counter = format!("{key}:i64max");
    assert_eq!(
        a.increment(counter.as_str(), i64::MAX, WINDOW).await,
        Ok(i64::MAX)
    );
    assert_eq!(
        b.increment(counter.as_str(), 1, WINDOW).await,
        Err(CacheError::NotACounter)
    );
    a.insert(key.as_str(), &b"v1"[..]).await.unwrap();
    assert_eq!(
        b.increment(key.as_str(), 1, WINDOW).await,
        Err(CacheError::NotACounter)
    );

    let cas_key = format!("{key}:cas");
    assert_eq!(
        a.compare_and_swap(cas_key.as_str(), None, &b"init"[..], WINDOW)
            .await,
        Ok(true)
    );
    assert_eq!(
        b.compare_and_swap(cas_key.as_str(), Some(&b"wrong"[..]), &b"next"[..], WINDOW)
            .await,
        Ok(false)
    );
    assert_eq!(
        b.compare_and_swap(cas_key.as_str(), Some(&b"init"[..]), &b"next"[..], WINDOW)
            .await,
        Ok(true)
    );
    assert_eq!(
        a.get(cas_key.as_str()).await.unwrap().as_deref(),
        Some(&b"next"[..])
    );

    assert_eq!(
        a.touch(cas_key.as_str(), Duration::from_secs(300)).await,
        Ok(true)
    );
    assert_eq!(
        b.touch(counter.as_str(), Duration::from_secs(300)).await,
        Ok(false)
    );

    let lock_name = format!("{key}:lock");
    let held = a
        .try_lock(lock_name.as_str(), Duration::from_secs(30))
        .await
        .unwrap()
        .expect("cluster lock acquired");
    assert!(
        b.try_lock(lock_name.as_str(), Duration::from_secs(30))
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(held.renew(Duration::from_secs(60)).await, Ok(true));
    assert_eq!(held.release().await, Ok(true));
    let taken = b
        .try_lock(lock_name.as_str(), Duration::from_secs(30))
        .await
        .unwrap()
        .expect("cluster lock released and re-acquired");
    assert_eq!(taken.release().await, Ok(true));

    let board = a.sorted("cluster-board");
    let board_b = b.sorted("cluster-board");
    board.add("alice", 10).await.unwrap();
    assert_eq!(board_b.incr("alice", 5).await, Ok(15));
    board_b.add("bob", 20).await.unwrap();
    assert_eq!(
        board.top(2).await.unwrap(),
        vec![("bob".to_owned(), 20), ("alice".to_owned(), 15)]
    );
    assert_eq!(board.rank("alice").await, Ok(Some(1)));
    assert_eq!(board.score("bob").await, Ok(Some(20)));
    assert_eq!(board.expire(WINDOW).await, Ok(true));
    assert_eq!(board.remove("bob").await, Ok(true));
    board.clear().await.unwrap();
    assert!(board_b.top(5).await.unwrap().is_empty());

    first.shutdown().await.unwrap();
    second.shutdown().await.unwrap();
}
