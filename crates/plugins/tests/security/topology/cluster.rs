use super::redis_topology::{Partition, docker, env, owner, password, rejoin_cluster};
use super::{
    Limits, global_key, peers, process, rejects, rides_out_failover, rides_out_partition, send,
    shares_global_and_route_tiers, shares_handler_counters,
};
use kxed_core::http::StatusCode;
use kxed_plugins::redis::RedisPool;
use kxed_plugins::redis::fred::prelude::Server;
use kxed_plugins::security::{RateBudget, RateLimitError, RateLimiter, SecurityRejectReason};
use std::collections::BTreeMap;
use std::net::Ipv4Addr;

const URL: &str = "KXED_TEST_REDIS_CLUSTER_URL";
const CONTAINER_PREFIX: &str = "KXED_TEST_REDIS_CLUSTER_CONTAINER_PREFIX";

/// 每个主节点取两个来源：限流 key 按来源地址的 hash tag 分到三个主节点，脚本必须在每个节点上都能执行。
fn peers_per_primary(pool: &RedisPool) -> BTreeMap<Server, Vec<Ipv4Addr>> {
    let mut grouped: BTreeMap<Server, Vec<Ipv4Addr>> = BTreeMap::new();
    for peer in peers() {
        let picked = grouped.entry(owner(pool, &global_key(peer))).or_default();
        if picked.len() < 2 {
            picked.push(peer);
        }
    }
    assert_eq!(
        grouped.len(),
        3,
        "254 sources must cover all three primaries: {grouped:?}"
    );
    assert!(
        grouped.values().all(|picked| picked.len() == 2),
        "{grouped:?}"
    );
    grouped
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs KXED_TEST_REDIS_CLUSTER_URL and the redis-cluster compose profile"]
async fn shared_redis_cluster_rate_limits_count_on_every_primary() {
    let url = env(URL);
    let mut first = process(&url, Limits::Tight).await;
    let mut second = process(&url, Limits::Tight).await;
    let pool = first.require_state::<RedisPool>().unwrap();
    for (primary, picked) in peers_per_primary(&pool) {
        println!(
            "sources {picked:?} count on primary {}:{}",
            primary.host, primary.port
        );
        shares_global_and_route_tiers(&first, &second, picked[0], picked[1]).await;
    }
    assert_eq!(rejects(&first, SecurityRejectReason::RateBackend), 0);
    assert_eq!(rejects(&second, SecurityRejectReason::RateBackend), 0);
    assert_eq!(rejects(&second, SecurityRejectReason::RateLimit), 6);
    first.shutdown().await.unwrap();
    second.shutdown().await.unwrap();
}

/// 64 个账户的计数 key 由 key 摘要作 hash tag，三个主节点各分不到的概率约为 3×(2/3)^64，可以忽略。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs KXED_TEST_REDIS_CLUSTER_URL and the redis-cluster compose profile"]
async fn handler_rate_limiters_share_counters_on_every_primary() {
    let url = env(URL);
    let mut first = process(&url, Limits::Loose).await;
    let mut second = process(&url, Limits::Loose).await;
    let limiters = [&first, &second].map(|running| running.require_state::<RateLimiter>().unwrap());
    shares_handler_counters(&limiters[0], &limiters[1], 64).await;

    // 覆盖 quota.lua 的 refund 与动态配额（hit_dynamic / refund_dynamic / clear_dynamic）在 Cluster 多主节点上的行为。
    let budget = RateBudget::try_per_minute(2, 2).unwrap();
    for idx in 0..16 {
        let subject = format!("dyn-cluster-{}-{idx}", std::process::id());
        assert_eq!(
            limiters[0]
                .hit_dynamic("cluster_dyn", &subject, budget, 2)
                .await
                .map(|s| s.remaining()),
            Ok(0)
        );
        assert!(matches!(
            limiters[1]
                .hit_dynamic("cluster_dyn", &subject, budget, 1)
                .await,
            Err(RateLimitError::Limited { .. })
        ));
        assert_eq!(
            limiters[1]
                .refund_dynamic("cluster_dyn", &subject, budget, 1)
                .await
                .map(|s| s.remaining()),
            Ok(1)
        );
        limiters[0]
            .clear_dynamic("cluster_dyn", &subject)
            .await
            .unwrap();
        assert_eq!(
            limiters[1]
                .peek_dynamic("cluster_dyn", &subject, budget)
                .await
                .map(|s| s.remaining()),
            Ok(2)
        );
    }
    first.shutdown().await.unwrap();
    second.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs KXED_TEST_REDIS_CLUSTER_URL, KXED_TEST_REDIS_CLUSTER_CONTAINER_PREFIX and the redis-cluster compose profile"]
async fn a_partition_from_the_cluster_fails_closed_then_recovers() {
    let url = env(URL);
    let mut first = process(&url, Limits::Loose).await;
    let mut second = process(&url, Limits::Loose).await;
    let peer = peers()[1];
    assert_eq!(send(&first, "/", peer).await.0, StatusCode::OK);
    assert_eq!(send(&second, "/", peer).await.0, StatusCode::OK);
    let partition = Partition::start(&env(CONTAINER_PREFIX), password(&url));
    rides_out_partition(&first, &second, peer, partition).await;
    first.shutdown().await.unwrap();
    second.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs KXED_TEST_REDIS_CLUSTER_URL, KXED_TEST_REDIS_CLUSTER_CONTAINER_PREFIX and the redis-cluster compose profile"]
async fn a_primary_failover_fails_closed_then_recovers() {
    let url = env(URL);
    let mut first = process(&url, Limits::Loose).await;
    let mut second = process(&url, Limits::Loose).await;
    let pool = first.require_state::<RedisPool>().unwrap();
    let peer = peers()[0];
    let primary = owner(&pool, &global_key(peer));
    assert_eq!(send(&first, "/", peer).await.0, StatusCode::OK);
    assert_eq!(send(&second, "/", peer).await.0, StatusCode::OK);

    let container = format!("{}{}", env(CONTAINER_PREFIX), primary.port);
    docker(&["kill", &container]);
    rides_out_failover(&first, &second, peer).await;
    rejoin_cluster(&container, primary.port, password(&url)).await;
    first.shutdown().await.unwrap();
    second.shutdown().await.unwrap();
}
