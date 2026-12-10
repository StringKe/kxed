use super::redis_topology::{docker, env, owner, password, rejoin_cluster, Partition};
use super::{
    generation_key, prefix, process, rides_out_failover, rides_out_partition,
    shares_values_and_invalidations, value_key,
};
use kxed_plugins::redis::fred::prelude::KeysInterface;
use kxed_plugins::redis::RedisPool;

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
