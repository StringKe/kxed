use super::*;
use crate::fabric::FabricPsk;
use crate::fabric::auth::KeySlot;
use kxed_core::SecretString;

const OLD: &str = "rotation-cluster-old-0123456789abcdef";
const NEW: &str = "rotation-cluster-new-0123456789abcdef";
const CLUSTER: &str = "psk-rotation-contract";

fn config(node: u128, generation: u64, primary: &str, accept: Option<&str>) -> FabricSettings {
    let mut config = controlled_config(node, CLUSTER);
    config.generation = generation;
    config.psk = Some(FabricPsk {
        primary: SecretString::from(primary),
        accept: accept.map(SecretString::from),
    });
    config.placement_quorum = 2;
    config
}

async fn boot(config: FabricSettings, others: &[FabricHandle]) -> FabricHandle {
    let mut config = config;
    config.seeds = others
        .iter()
        .map(|other| other.gossip_advertise().unwrap().to_string())
        .collect();
    FabricHandle::boot(config, CountingHandler::new())
        .await
        .unwrap()
}

/// 三个进程彼此可见、两两有 session，且任何一侧都没有记到认证拒绝。
async fn assert_full_mesh_without_rejects(nodes: &[FabricHandle], stage: &str) {
    let mut expected: Vec<_> = nodes.iter().map(FabricHandle::local_id).collect();
    expected.sort();
    tokio::time::timeout(EVENT_LIMIT, async {
        while !nodes
            .iter()
            .all(|node| node.live_nodes() == expected && node.session_count() == nodes.len() - 1)
        {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("{stage}: the rotating cluster did not stay a full mesh"));
    for node in nodes {
        let metrics = node.metrics();
        assert_eq!(metrics.auth_reject.load(Ordering::Relaxed), 0, "{stage}");
        assert_eq!(
            metrics.gossip_auth_reject.load(Ordering::Relaxed),
            0,
            "{stage}"
        );
    }
}

/// 三阶段滚动轮换：A 全部接受新钥，B 全部改发新钥并接受前代密钥，C 去掉前代密钥。每次只重启一个进程，任何时刻集群都保持全连通、没有认证拒绝；B 阶段混布时前代密钥只经 accept 槽进入。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_three_stage_rolling_rotation_never_partitions_the_cluster() {
    let mut nodes = Vec::new();
    for node in [100, 200, 300] {
        let handle = boot(config(node, 1, OLD, None), &nodes).await;
        nodes.push(handle);
    }
    assert_full_mesh_without_rejects(&nodes, "initial").await;
    let stages: [(&str, &str, Option<&str>); 3] = [
        ("A", OLD, Some(NEW)),
        ("B", NEW, Some(OLD)),
        ("C", NEW, None),
    ];
    for (generation, (stage, primary, accept)) in (2..).zip(stages) {
        for index in 0..nodes.len() {
            let node = nodes.remove(index);
            let id = node.local_id().0;
            node.shutdown().await;
            let restarted = boot(config(id, generation, primary, accept), &nodes).await;
            nodes.insert(index, restarted);
            assert_full_mesh_without_rejects(&nodes, stage).await;
        }
    }
    let accepted_by_accept_key: u64 = nodes
        .iter()
        .map(|node| node.metrics().keys.psk_accepts(KeySlot::Accept))
        .sum();
    assert_eq!(accepted_by_accept_key, 0, "stage C has no accept key");
    for node in &nodes {
        assert!(node.metrics().keys.gossip_accepts(KeySlot::Primary) > 0);
        assert!(
            node.metrics()
                .render(&[])
                .contains("kxed_fabric_psk_accept_configured 0")
        );
    }
    for node in nodes {
        node.shutdown().await;
    }
}

/// 混布时持 (新钥, 接受前代密钥) 的进程收到前代密钥的握手与 gossip，按 accept 槽计数，配置 gauge 为 1。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_peer_on_the_previous_key_is_counted_on_the_accept_slot() {
    let rotated = boot(config(200, 1, NEW, Some(OLD)), &[]).await;
    let previous = boot(
        config(100, 1, OLD, Some(NEW)),
        std::slice::from_ref(&rotated),
    )
    .await;
    let pair = [previous, rotated];
    assert_full_mesh_without_rejects(&pair, "mixed").await;
    let metrics = pair[1].metrics();
    tokio::time::timeout(EVENT_LIMIT, async {
        while metrics.keys.gossip_accepts(KeySlot::Accept) == 0 {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("gossip sealed with the previous key reached the accept slot");
    let accepted = metrics.keys.psk_accepts(KeySlot::Accept)
        + pair[0].metrics().keys.psk_accepts(KeySlot::Accept);
    assert!(
        accepted >= 1,
        "the session responder authenticated the peer with the accept key"
    );
    assert!(
        metrics
            .render(&[])
            .contains("kxed_fabric_psk_accept_configured 1")
    );
    for node in pair {
        node.shutdown().await;
    }
}
