use super::support::{docker, env, Sentinel};
use super::{prefix, process, rides_out_failover, shares_values_and_invalidations};

const URL: &str = "KXED_TEST_REDIS_SENTINEL_URL";
const CONTAINER_PREFIX: &str = "KXED_TEST_REDIS_SENTINEL_CONTAINER_PREFIX";

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs KXED_TEST_REDIS_SENTINEL_URL and the redis-sentinel compose profile"]
async fn processes_share_reads_and_invalidations_through_the_sentinel_master() {
    let url = env(URL);
    let prefix = prefix("sentinel-share");
    let (mut first, a) = process(&url, &prefix).await;
    let (mut second, b) = process(&url, &prefix).await;
    shares_values_and_invalidations(&a, &b, "user:1").await;
    first.shutdown().await.unwrap();
    second.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs KXED_TEST_REDIS_SENTINEL_URL, KXED_TEST_REDIS_SENTINEL_CONTAINER_PREFIX and the redis-sentinel compose profile"]
async fn a_master_failover_keeps_cache_calls_bounded_then_recovers() {
    let url = env(URL);
    let sentinel = Sentinel::connect(&url).await;
    sentinel.settled().await;
    let prefix = prefix("sentinel-failover");
    let (mut first, a) = process(&url, &prefix).await;
    let (mut second, b) = process(&url, &prefix).await;
    a.insert("user:1", &b"before"[..]).await.unwrap();
    assert!(b.get("user:1").await.unwrap().is_some());

    let master = sentinel.master_port().await;
    let container = format!("{}{master}", env(CONTAINER_PREFIX));
    docker(&["kill", &container]);
    rides_out_failover(&a, &b, "user:1").await;
    assert_ne!(
        sentinel.master_port().await,
        master,
        "sentinel must report the promoted replica"
    );
    sentinel.rejoin(&container, master).await;
    sentinel.close().await;
    first.shutdown().await.unwrap();
    second.shutdown().await.unwrap();
}
