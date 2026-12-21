use std::sync::Arc;
use std::time::Duration;

use kxed_core::testing::EVENT_LIMIT;
use kxed_core::ConfigLoader;
use tokio::sync::watch;

use crate::redis::{is_same_slot, key_slot, RedisConfig};

use super::*;

#[tokio::test]
async fn redis_slot_lease_keys_are_escaped_and_strictly_same_slot() {
    let config = ConfigLoader::testing()
        .with_override("redis.url", "redis-cluster://127.0.0.1:30001")
        .unwrap()
        .load()
        .unwrap()
        .config::<RedisConfig>()
        .unwrap();
    let pool = Arc::new(
        config
            .build_pool(config.client_config().await.unwrap())
            .unwrap(),
    );

    for (prefix, pool_name, node_id, dead_node) in [
        ("kxed:slot_lease", "smpp_acct_a", "node-a", "node-b"),
        (
            "app:{hijack}%7B:v1:",
            "pool}1{2%3",
            "node:{x}%7D",
            "dead:{y}%25",
        ),
        ("", "", "{node}", "{dead}"),
    ] {
        let store = RedisSlotLeaseStore::new(Arc::clone(&pool), prefix);
        let keys = [
            store.epoch_key(pool_name, 0),
            store.epoch_key(pool_name, 7),
            store.slot_key(pool_name, 0),
            store.slot_key(pool_name, 7),
            store.nodes_key(pool_name),
            store.node_key(pool_name, node_id),
            store.takeover_key(pool_name, dead_node),
        ];
        assert!(
            is_same_slot(&keys),
            "all slot lease keys must land in one cluster slot: {keys:?}"
        );
        // 每个键仅包含一对未转义的花括号，确保 prefix/node_id/dead_node 不会注入额外 hash tag
        for key in &keys {
            assert_eq!(key.matches('{').count(), 1, "unexpected '{{' in {key}");
            assert_eq!(key.matches('}').count(), 1, "unexpected '}}' in {key}");
        }
        assert_eq!(key_slot(&keys[0]), key_slot(&keys[5]));
        assert_eq!(key_slot(&keys[0]), key_slot(&keys[6]));
    }
}

#[tokio::test]
async fn slot_lease_pool_enforces_fair_share_epoch_fence_and_rebalance() {
    let store = MemorySlotLeaseStore::new();
    let options = SlotLeaseOptions::default()
        .with_lease_duration(Duration::from_millis(400))
        .with_renew_interval(Duration::from_millis(40))
        .with_local_deadline(Duration::from_millis(200))
        .with_node_ttl(Duration::from_millis(500));

    let node_a =
        SlotLeasePool::memory("smpp_acct_a", "node-a", 3, store.clone(), options.clone()).unwrap();
    let node_b = SlotLeasePool::memory("smpp_acct_a", "node-b", 3, store.clone(), options).unwrap();

    let hb_a = node_a.heartbeat_and_discover().await.unwrap();
    assert_eq!(hb_a.alive_nodes, 1);
    assert_eq!(node_a.fair_share(), 3);

    let lease0 = node_a.try_acquire(0).await.unwrap().unwrap();
    let lease1 = node_a.try_acquire(1).await.unwrap().unwrap();
    let lease2 = node_a.try_acquire(2).await.unwrap().unwrap();
    assert_eq!(lease0.epoch, 1);
    assert_eq!(node_a.held_slots(), vec![0, 1, 2]);

    node_b.heartbeat_and_discover().await.unwrap();
    let hb_a2 = node_a.heartbeat_and_discover().await.unwrap();
    assert_eq!(hb_a2.alive_nodes, 2);
    assert_eq!(node_a.fair_share(), 2);

    let (_cancel_tx, mut cancel_rx) = watch::channel(false);
    let reason = tokio::time::timeout(
        EVENT_LIMIT,
        node_a.maintain_until_lost(&lease2, &mut cancel_rx),
    )
    .await
    .unwrap();
    assert_eq!(reason, SlotLeaseReleaseReason::Rebalance);
    node_a.release(&lease2).await.unwrap();
    assert_eq!(node_a.held_slots(), vec![0, 1]);

    let lease2_b = node_b.try_acquire(2).await.unwrap().unwrap();
    assert_eq!(lease2_b.epoch, 2);
    assert_eq!(lease2_b.node_id, "node-b");

    node_a.release(&lease0).await.unwrap();
    node_a.release(&lease1).await.unwrap();
    node_b.release(&lease2_b).await.unwrap();
}

#[tokio::test]
async fn slot_lease_pool_disconnects_before_ttl_on_renew_failure_and_handles_dead_node_takeover() {
    let store = MemorySlotLeaseStore::new();
    let options = SlotLeaseOptions::default()
        .with_lease_duration(Duration::from_millis(600))
        .with_renew_interval(Duration::from_millis(30))
        .with_local_deadline(Duration::from_millis(120))
        .with_node_ttl(Duration::from_millis(100))
        .with_takeover_ttl(Duration::from_millis(500));

    let node_a =
        SlotLeasePool::memory("pool_dead", "node-a", 2, store.clone(), options.clone()).unwrap();
    let node_b = SlotLeasePool::memory("pool_dead", "node-b", 2, store.clone(), options).unwrap();

    node_a.heartbeat_and_discover().await.unwrap();
    let lease = node_a.try_acquire(0).await.unwrap().unwrap();

    store.set_fail_renew(true);
    let (_tx, mut rx) = watch::channel(false);
    let reason = tokio::time::timeout(EVENT_LIMIT, node_a.maintain_until_lost(&lease, &mut rx))
        .await
        .unwrap();
    assert_eq!(reason, SlotLeaseReleaseReason::LeaseLost);
    store.set_fail_renew(false);
    node_a.release(&lease).await.unwrap();

    tokio::time::sleep(Duration::from_millis(140)).await;
    let hb_b = node_b.heartbeat_and_discover().await.unwrap();
    assert_eq!(hb_b.alive_nodes, 1);
    assert_eq!(hb_b.dead_nodes, vec!["node-a".to_owned()]);

    assert!(node_b.hold_takeover("node-a").await.unwrap());
    assert!(!node_a.hold_takeover("node-a").await.unwrap());
    node_b.complete_takeover("node-a").await.unwrap();

    let hb_after = node_b.heartbeat_and_discover().await.unwrap();
    assert!(hb_after.dead_nodes.is_empty());
}

#[tokio::test]
#[ignore = "requires local redis server on 127.0.0.1:6379 or KXED_TEST_REDIS_URL"]
async fn shared_redis_slot_lease_contract() {
    use fred::interfaces::ClientLike;

    let url = std::env::var("KXED_TEST_REDIS_URL")
        .unwrap_or_else(|_| "redis://127.0.0.1:6379".to_owned());
    let repository = ConfigLoader::testing()
        .with_override("redis.url", url)
        .unwrap()
        .load()
        .unwrap();
    let config = repository.config::<RedisConfig>().unwrap();
    let pool = Arc::new(
        config
            .build_pool(config.client_config().await.unwrap())
            .unwrap(),
    );
    pool.init().await.unwrap();

    let suffix = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let pool_name = format!("test_slot_lease_{suffix}");
    let options = SlotLeaseOptions::default()
        .with_lease_duration(Duration::from_millis(800))
        .with_renew_interval(Duration::from_millis(80))
        .with_local_deadline(Duration::from_millis(400))
        .with_node_ttl(Duration::from_millis(250))
        .with_takeover_ttl(Duration::from_secs(2));

    let node_a =
        SlotLeasePool::redis(&pool_name, "node-a", 3, Arc::clone(&pool), options.clone()).unwrap();
    let node_b = SlotLeasePool::redis(&pool_name, "node-b", 3, Arc::clone(&pool), options).unwrap();

    assert_eq!(
        node_a.heartbeat_and_discover().await.unwrap().alive_nodes,
        1
    );
    let lease0 = node_a.try_acquire(0).await.unwrap().unwrap();
    assert_eq!(lease0.epoch, 1);
    assert!(node_b.try_acquire(0).await.unwrap().is_none());

    node_b.heartbeat_and_discover().await.unwrap();
    assert_eq!(
        node_a.heartbeat_and_discover().await.unwrap().alive_nodes,
        2
    );
    assert_eq!(node_a.fair_share(), 2);

    let lease1 = node_a.try_acquire(1).await.unwrap().unwrap();
    assert!(node_a.try_acquire(2).await.unwrap().is_none());

    let lease2 = node_b.try_acquire(2).await.unwrap().unwrap();
    assert_eq!(lease2.node_id, "node-b");

    node_a.release(&lease0).await.unwrap();
    let lease0_re = node_b.try_acquire(0).await.unwrap().unwrap();
    assert_eq!(lease0_re.epoch, 2);

    tokio::time::sleep(Duration::from_millis(320)).await;
    let hb = node_b.heartbeat_and_discover().await.unwrap();
    assert_eq!(hb.dead_nodes, vec!["node-a".to_owned()]);
    assert!(node_b.hold_takeover("node-a").await.unwrap());
    node_b.complete_takeover("node-a").await.unwrap();

    node_a.release(&lease1).await.unwrap();
    node_b.release(&lease2).await.unwrap();
    node_b.release(&lease0_re).await.unwrap();
    let _ = node_b.complete_takeover("node-b").await;
    pool.quit().await.unwrap();
}
