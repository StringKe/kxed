mod common;

use common::TestCluster;
use kxed_plugins::consensus::{
    ClientRequestId, ConsensusEngine, KvCommand, KvQuery, KvQueryResponse, KvResponse, NodeId,
    NodeRole,
};
use std::time::Duration;

#[tokio::test]
async fn three_node_election_batch_commit_forwarding_and_idempotency() {
    let cluster = TestCluster::start(&[1, 2, 3], 1000, 64 * 1024).await;
    let leader_id = cluster
        .wait_for_leader(&[1, 2, 3], Duration::from_secs(3))
        .await;
    let follower_id = [1, 2, 3].into_iter().find(|&id| id != leader_id).unwrap();

    // 等待 Follower 认知到 Leader
    tokio::time::sleep(Duration::from_millis(120)).await;

    // 1. Leader 批量提交
    let batch = vec![
        (
            KvCommand::Put {
                key: b"k1".to_vec(),
                value: b"v1".to_vec(),
            },
            None,
        ),
        (
            KvCommand::Put {
                key: b"k2".to_vec(),
                value: b"v2".to_vec(),
            },
            None,
        ),
        (
            KvCommand::Put {
                key: b"k3".to_vec(),
                value: b"v3".to_vec(),
            },
            None,
        ),
    ];
    let resps = cluster.engines[&leader_id]
        .propose_batch(batch)
        .await
        .unwrap();
    assert_eq!(resps.len(), 3);
    assert_eq!(resps[0], KvResponse::Previous(None));

    // 2. Follower 透明写转发 + 幂等去重表防双写
    let req_id = ClientRequestId::new(100, 1);
    let first = cluster.engines[&follower_id]
        .propose(
            KvCommand::CompareAndSwap {
                key: b"cas-key".to_vec(),
                expected: None,
                new_value: Some(b"first".to_vec()),
            },
            Some(req_id),
        )
        .await
        .unwrap();
    assert_eq!(
        first,
        KvResponse::CasResult {
            swapped: true,
            current: Some(b"first".to_vec()),
        }
    );

    // 重复提交同一 (client_id, request_seq)，幂等表必须直接返回原结果而不再次执行 CAS
    let retry = cluster.engines[&leader_id]
        .propose(
            KvCommand::CompareAndSwap {
                key: b"cas-key".to_vec(),
                expected: None,
                new_value: Some(b"second".to_vec()),
            },
            Some(req_id),
        )
        .await
        .unwrap();
    assert_eq!(retry, first);

    // 3. Leader 和 Follower 均支持 ReadIndex 线性一致读
    let val_on_follower = cluster.engines[&follower_id]
        .linearizable_read(KvQuery::Get {
            key: b"k2".to_vec(),
        })
        .await
        .unwrap();
    assert_eq!(
        val_on_follower,
        KvQueryResponse::Value(Some(b"v2".to_vec()))
    );

    let cas_val = cluster.engines[&leader_id]
        .linearizable_read(KvQuery::Get {
            key: b"cas-key".to_vec(),
        })
        .await
        .unwrap();
    assert_eq!(cas_val, KvQueryResponse::Value(Some(b"first".to_vec())));

    cluster.shutdown_all().await;
}

#[tokio::test]
async fn leader_crash_failover_and_minority_partition_rejection() {
    let cluster = TestCluster::start(&[1, 2, 3], 1000, 64 * 1024).await;
    let leader_id = cluster
        .wait_for_leader(&[1, 2, 3], Duration::from_secs(3))
        .await;

    cluster.engines[&leader_id]
        .propose(
            KvCommand::Put {
                key: b"before-failover".to_vec(),
                value: b"durable".to_vec(),
            },
            None,
        )
        .await
        .unwrap();

    // 将旧 Leader 隔离为少数派（1 vs 2）
    cluster.network.isolate(leader_id, &[1, 2, 3]);
    let majority: Vec<NodeId> = [1, 2, 3]
        .into_iter()
        .filter(|&id| id != leader_id)
        .collect();

    // 少数派写入必须失败（超时或失主），不可提交
    let minority_res = cluster.engines[&leader_id]
        .propose(
            KvCommand::Put {
                key: b"minority-write".to_vec(),
                value: b"must-fail".to_vec(),
            },
            None,
        )
        .await;
    assert!(
        minority_res.is_err(),
        "minority partition must reject writes, got {minority_res:?}"
    );

    // 多数派自动切主并继续写入，已提交数据不丢失
    let new_leader = cluster
        .wait_for_leader(&majority, Duration::from_secs(3))
        .await;
    assert_ne!(new_leader, leader_id);

    let preserved = cluster.engines[&new_leader]
        .linearizable_read(KvQuery::Get {
            key: b"before-failover".to_vec(),
        })
        .await
        .unwrap();
    assert_eq!(preserved, KvQueryResponse::Value(Some(b"durable".to_vec())));

    cluster.engines[&new_leader]
        .propose(
            KvCommand::Put {
                key: b"after-failover".to_vec(),
                value: b"committed".to_vec(),
            },
            None,
        )
        .await
        .unwrap();

    // 恢复网络分区，旧 Leader 自动降级并追赶全部新日志
    cluster.network.heal_all();
    tokio::time::sleep(Duration::from_millis(250)).await;

    let old_leader_status = cluster.engines[&leader_id].status();
    assert_eq!(old_leader_status.role, NodeRole::Follower);

    let caught_up = cluster.engines[&leader_id]
        .linearizable_read(KvQuery::Get {
            key: b"after-failover".to_vec(),
        })
        .await
        .unwrap();
    assert_eq!(
        caught_up,
        KvQueryResponse::Value(Some(b"committed".to_vec()))
    );

    // 少数派未提交的写绝不能出现
    let ghost = cluster.engines[&leader_id]
        .linearizable_read(KvQuery::Get {
            key: b"minority-write".to_vec(),
        })
        .await
        .unwrap();
    assert_eq!(ghost, KvQueryResponse::Value(None));

    cluster.shutdown_all().await;
}
