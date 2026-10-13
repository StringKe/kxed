use super::support::{docker, env, Sentinel};
use super::{
    peers, process, rejects, rides_out_failover, send, shares_global_and_route_tiers,
    shares_handler_counters, Limits,
};
use axum::http::StatusCode;
use kxed_plugin_security::{RateLimiter, SecurityReject};

const URL: &str = "KXED_TEST_REDIS_SENTINEL_URL";
const CONTAINER_PREFIX: &str = "KXED_TEST_REDIS_SENTINEL_CONTAINER_PREFIX";

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs KXED_TEST_REDIS_SENTINEL_URL and the redis-sentinel compose profile"]
async fn processes_share_rate_limits_through_the_sentinel_master() {
    let url = env(URL);
    let mut first = process(&url, Limits::Tight).await;
    let mut second = process(&url, Limits::Tight).await;
    let peers = peers();
    shares_global_and_route_tiers(&first, &second, peers[0], peers[1]).await;
    let limiters = [&first, &second].map(|running| running.require_state::<RateLimiter>().unwrap());
    shares_handler_counters(&limiters[0], &limiters[1], 8).await;
    assert_eq!(rejects(&first, SecurityReject::RateBackend), 0);
    assert_eq!(rejects(&second, SecurityReject::RateBackend), 0);
    first.shutdown().await.unwrap();
    second.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs KXED_TEST_REDIS_SENTINEL_URL, KXED_TEST_REDIS_SENTINEL_CONTAINER_PREFIX and the redis-sentinel compose profile"]
async fn a_master_failover_fails_closed_then_recovers() {
    let url = env(URL);
    let sentinel = Sentinel::connect(&url).await;
    sentinel.settled().await;
    let mut first = process(&url, Limits::Loose).await;
    let mut second = process(&url, Limits::Loose).await;
    let peer = peers()[0];
    assert_eq!(send(&first, "/", peer).await.0, StatusCode::OK);
    assert_eq!(send(&second, "/", peer).await.0, StatusCode::OK);

    let master = sentinel.master_port().await;
    let container = format!("{}{master}", env(CONTAINER_PREFIX));
    docker(&["kill", &container]);
    rides_out_failover(&first, &second, peer).await;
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
