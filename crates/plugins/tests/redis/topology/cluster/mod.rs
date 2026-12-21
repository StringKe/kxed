mod redirect;

use super::{
    boot, command, docker, env, node, password, ready_again, recover_writes, replication, unique,
    until,
};
use kxed_plugins::redis::fred::prelude::{
    ClientLike, ClusterInterface, KeysInterface, Server, Value,
};
use kxed_plugins::redis::fred::util::redis_keyslot;
use kxed_plugins::redis::{
    del_keys, is_same_slot, mget_values, tagged_key, RedisPool, SlotLeaseOptions, SlotLeasePool,
};
use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::{Duration, Instant};

const URL: &str = "KXED_TEST_REDIS_CLUSTER_URL";
const CONTAINER_PREFIX: &str = "KXED_TEST_REDIS_CLUSTER_CONTAINER_PREFIX";

fn owner(pool: &RedisPool, key: &str) -> Server {
    let routing = pool
        .next()
        .cached_cluster_state()
        .expect("a cluster client caches the slot map");
    routing
        .get_server(redis_keyslot(key.as_bytes()))
        .expect("every slot has an owner")
        .clone()
}

#[tokio::test]
#[ignore = "needs KXED_TEST_REDIS_CLUSTER_URL and the redis-cluster compose profile"]
async fn a_pipeline_spreads_keys_over_every_primary_and_reads_them_back() {
    let (mut manager, pool) = boot(env(URL)).await;
    let keys: Vec<String> = (0..64)
        .map(|index| unique(&format!("spread-{index}")))
        .collect();
    let owners: BTreeSet<Server> = keys.iter().map(|key| owner(&pool, key)).collect();
    assert_eq!(
        owners.len(),
        3,
        "64 random keys must cover all three primaries: {owners:?}"
    );

    let client = pool.next();
    let pipeline = client.pipeline();
    for (index, key) in keys.iter().enumerate() {
        pipeline
            .set::<(), _, _>(key.as_str(), index as i64, None, None, false)
            .await
            .unwrap();
    }
    let written: Vec<Value> = pipeline.all().await.unwrap();
    assert_eq!(written.len(), keys.len());
    let pipeline = client.pipeline();
    for key in &keys {
        pipeline.get::<(), _>(key.as_str()).await.unwrap();
    }
    let read: Vec<i64> = pipeline.all().await.unwrap();
    assert_eq!(read, (0..64).collect::<Vec<i64>>());

    let pipeline = client.pipeline();
    for key in &keys {
        pipeline.del::<(), _>(key.as_str()).await.unwrap();
    }
    let deleted: Vec<i64> = pipeline.all().await.unwrap();
    assert_eq!(deleted, vec![1; 64]);
    manager.shutdown().await.unwrap();
}

#[tokio::test]
#[ignore = "needs KXED_TEST_REDIS_CLUSTER_URL and the redis-cluster compose profile"]
async fn multi_key_commands_need_one_slot_and_report_crossslot_otherwise() {
    let (mut manager, pool) = boot(env(URL)).await;
    let tag = unique("tagged");
    let tagged = [format!("{{{tag}}}:a"), format!("{{{tag}}}:b")];
    pool.mset(vec![(tagged[0].as_str(), "a"), (tagged[1].as_str(), "b")])
        .await
        .unwrap();
    let values: Vec<String> = pool
        .mget(vec![tagged[0].as_str(), tagged[1].as_str()])
        .await
        .unwrap();
    assert_eq!(values, ["a", "b"]);

    let (left, right) = (unique("left"), unique("right"));
    let right = (0..)
        .map(|index| format!("{right}:{index}"))
        .find(|candidate| redis_keyslot(candidate.as_bytes()) != redis_keyslot(left.as_bytes()))
        .unwrap();
    let error = pool
        .mget::<Vec<Option<String>>, _>(vec![left.as_str(), right.as_str()])
        .await
        .unwrap_err();
    assert!(error.to_string().contains("CROSSSLOT"), "{error}");

    let deleted: i64 = pool
        .del(vec![tagged[0].as_str(), tagged[1].as_str()])
        .await
        .unwrap();
    assert_eq!(deleted, 2);
    manager.shutdown().await.unwrap();
}

#[tokio::test]
#[ignore = "needs KXED_TEST_REDIS_CLUSTER_URL and the redis-cluster compose profile"]
async fn startup_skips_an_unreachable_seed_node() {
    let url = env(URL);
    let (scheme, rest) = url.split_once('@').unwrap();
    let (first, query) = rest.split_once('?').unwrap();
    // 25397 不在 compose 发布的端口段内，连接被拒绝；其余 seed 仍能给出完整 slot map。
    let (mut manager, pool) = boot(format!("{scheme}@127.0.0.1:25397?node={first}&{query}")).await;
    let key = unique("seed");
    pool.set::<(), _, _>(key.as_str(), "ok", None, None, false)
        .await
        .unwrap();
    let deleted: i64 = pool.del(key.as_str()).await.unwrap();
    assert_eq!(deleted, 1);
    manager.shutdown().await.unwrap();
}

#[tokio::test]
#[ignore = "needs KXED_TEST_REDIS_CLUSTER_URL, KXED_TEST_REDIS_CLUSTER_CONTAINER_PREFIX and the redis-cluster compose profile"]
async fn a_primary_failover_recovers_pool_reads_and_writes() {
    let url = env(URL);
    let secret = password(&url);
    let (mut manager, pool) = boot(url).await;
    let key = unique("failover");
    let primary = owner(&pool, &key);
    pool.set::<(), _, _>(key.as_str(), "before", None, None, false)
        .await
        .unwrap();
    let primary_node = node(primary.port, secret.clone()).await;
    let acknowledged: i64 = command(&primary_node, "WAIT", vec!["1".into(), "5000".into()])
        .await
        .unwrap();
    assert_eq!(
        acknowledged, 1,
        "the replica must hold the key before its primary is killed"
    );
    primary_node.quit().await.unwrap();

    let container = format!("{}{}", env(CONTAINER_PREFIX), primary.port);
    docker(&["kill", &container]);
    let started = Instant::now();
    let read_back = until("the replicated key after failover", || async {
        match pool.get::<Option<String>, _>(key.as_str()).await {
            Ok(Some(value)) if value == "before" => Ok(started.elapsed()),
            other => Err(format!("{other:?}")),
        }
    })
    .await;
    let recovered = recover_writes(&pool, &key, started).await;
    println!("redis-cluster primary {}:{} killed; pool read the replicated key after {read_back:?}, writes recovered after {recovered:?}", primary.host, primary.port);
    // 恢复后每个 pool client 的首条命令都要直接成功，并把 slot 缓存换到被提升的从节点。
    let expected: Option<String> = pool.get(key.as_str()).await.unwrap();
    let slot = redis_keyslot(key.as_bytes());
    for client in pool.clients() {
        let read: Option<String> = client.get(key.as_str()).await.unwrap();
        assert_eq!(read, expected);
        let cached = client.cached_cluster_state().unwrap();
        assert_ne!(
            cached.get_server(slot),
            Some(&primary),
            "the slot must move to the promoted replica"
        );
    }
    ready_again(&manager).await;

    docker(&["start", &container]);
    let restarted = node(primary.port, secret).await;
    until("the old primary rejoining as a replica", || async {
        let info = replication(&restarted).await?;
        let state: String = command(&restarted, "CLUSTER", vec!["INFO".into()])
            .await
            .map_err(|error| error.to_string())?;
        let joined = info.contains("role:slave")
            && info.contains("master_link_status:up")
            && state.contains("cluster_state:ok");
        if joined {
            Ok(())
        } else {
            Err(info)
        }
    })
    .await;
    restarted.quit().await.unwrap();
    let deleted: i64 = pool.del(key.as_str()).await.unwrap();
    assert_eq!(deleted, 1);
    manager.shutdown().await.unwrap();
}

#[tokio::test]
#[ignore = "needs KXED_TEST_REDIS_CLUSTER_URL and the redis-cluster compose profile"]
async fn cluster_helpers_mget_values_and_del_keys_handle_cross_slot_batches_in_order() {
    let (mut manager, pool) = boot(env(URL)).await;
    let keys: Vec<String> = (0..64)
        .map(|index| unique(&format!("batch-{index}")))
        .collect();
    let owners: BTreeSet<Server> = keys.iter().map(|key| owner(&pool, key)).collect();
    assert_eq!(
        owners.len(),
        3,
        "64 cross-slot keys must cover all three primaries: {owners:?}"
    );
    assert!(!is_same_slot(&keys));

    for (index, key) in keys.iter().enumerate() {
        if index % 4 != 0 {
            pool.set::<(), _, _>(key.as_str(), format!("val-{index}"), None, None, false)
                .await
                .unwrap();
        }
    }

    // 构造含重复键与缺失键的跨槽读取顺序，验证结果按原下标精确还原
    let mut query = keys.clone();
    query.push(keys[1].clone());
    query.push(keys[0].clone());
    let values: Vec<Option<String>> = mget_values(&pool, &query).await.unwrap();
    let mut expected: Vec<Option<String>> = (0..64)
        .map(|index| (index % 4 != 0).then(|| format!("val-{index}")))
        .collect();
    expected.push(Some("val-1".to_owned()));
    expected.push(None);
    assert_eq!(values, expected);

    // 跨槽批量删除并返回实际删除键数（64 个里写入了 48 个）
    let deleted = del_keys(&pool, &keys).await.unwrap();
    assert_eq!(deleted, 48);
    assert_eq!(del_keys(&pool, &keys).await.unwrap(), 0);
    manager.shutdown().await.unwrap();
}

#[tokio::test]
#[ignore = "needs KXED_TEST_REDIS_CLUSTER_URL and the redis-cluster compose profile"]
async fn slot_lease_pool_runs_full_lifecycle_on_cluster_with_special_characters() {
    let (mut manager, pool) = boot(env(URL)).await;
    let pool = Arc::new(pool);
    let prefix = format!("kxed:{{cluster}}%test:{}", unique("lease"));
    let pool_name = format!("acct{{a}}b%c:{}", unique("pool"));
    let node_a_id = "node:{a}%1";
    let node_b_id = "node:{b}%2";

    assert!(is_same_slot(&[
        tagged_key(&prefix, &pool_name, "nodes"),
        tagged_key(&prefix, &pool_name, "slot:0"),
    ]));

    let options = SlotLeaseOptions::default()
        .with_key_prefix(prefix)
        .with_lease_duration(Duration::from_millis(800))
        .with_renew_interval(Duration::from_millis(80))
        .with_local_deadline(Duration::from_millis(400))
        .with_node_ttl(Duration::from_millis(250))
        .with_takeover_ttl(Duration::from_secs(2));

    let node_a =
        SlotLeasePool::redis(&pool_name, node_a_id, 2, Arc::clone(&pool), options.clone()).unwrap();
    let node_b =
        SlotLeasePool::redis(&pool_name, node_b_id, 2, Arc::clone(&pool), options).unwrap();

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
    let lease1 = node_b.try_acquire(1).await.unwrap().unwrap();
    node_a.release(&lease0).await.unwrap();
    // 两节点均存活时单节点公平配额上限为 1，已持有 slot 1 的 node_b 不会超额抢占 slot 0
    assert!(node_b.try_acquire(0).await.unwrap().is_none());

    tokio::time::sleep(Duration::from_millis(320)).await;
    let hb = node_b.heartbeat_and_discover().await.unwrap();
    assert_eq!(hb.alive_nodes, 1);
    assert_eq!(hb.dead_nodes, vec![node_a_id.to_owned()]);
    assert!(node_b.hold_takeover(node_a_id).await.unwrap());
    assert!(node_b.hold_takeover(node_a_id).await.unwrap());
    assert!(!node_a.hold_takeover(node_a_id).await.unwrap());
    node_b.complete_takeover(node_a_id).await.unwrap();

    // 存活节点降至 1 后公平配额升至 2，node_b 可接管 slot 0 且 epoch 递增至 2
    let lease0_re = node_b.try_acquire(0).await.unwrap().unwrap();
    assert_eq!(lease0_re.epoch, 2);

    node_b.release(&lease1).await.unwrap();
    node_b.release(&lease0_re).await.unwrap();
    let _ = node_b.complete_takeover(node_b_id).await;
    manager.shutdown().await.unwrap();
}
