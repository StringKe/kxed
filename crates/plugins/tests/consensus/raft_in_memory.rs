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

#[tokio::test]
async fn raft_propose_batch_dedup_window_replicas_and_restart_replay() {
    for cap in [0usize, 1, 2, 10_000] {
        let mut cluster = TestCluster::start_with_dedup(&[1, 2, 3], 1000, 64 * 1024, cap).await;
        let leader_id = cluster
            .wait_for_leader(&[1, 2, 3], Duration::from_secs(3))
            .await;
        let follower_id = [1, 2, 3].into_iter().find(|&id| id != leader_id).unwrap();
        tokio::time::sleep(Duration::from_millis(120)).await;

        let expect_dedup_hit = cap >= 2;
        let expected_value = if expect_dedup_hit { b'B' } else { b'A' };
        let expected_third = if expect_dedup_hit {
            KvResponse::Previous(None)
        } else {
            KvResponse::Previous(Some(vec![b'B']))
        };

        for batch in [false, true] {
            let key = if batch {
                b"batch".to_vec()
            } else {
                b"direct".to_vec()
            };
            let put = |v: u8| KvCommand::Put {
                key: key.clone(),
                value: vec![v],
            };
            let x = ClientRequestId::new(if batch { 101 } else { 1 }, 1);
            let y = ClientRequestId::new(if batch { 102 } else { 2 }, 1);
            let ops = vec![
                (put(b'A'), Some(x)),
                (put(b'B'), Some(y)),
                (put(b'A'), Some(x)),
            ];

            let replies = if batch {
                cluster.engines[&leader_id]
                    .propose_batch(ops)
                    .await
                    .unwrap()
            } else {
                let mut out = Vec::with_capacity(ops.len());
                for (op, id) in ops {
                    out.push(cluster.engines[&leader_id].propose(op, id).await.unwrap());
                }
                out
            };

            assert_eq!(
                replies,
                vec![
                    KvResponse::Previous(None),
                    KvResponse::Previous(Some(vec![b'A'])),
                    expected_third.clone(),
                ],
                "raft cap={cap} batch={batch}"
            );

            for node in [leader_id, follower_id] {
                let value = cluster.engines[&node]
                    .linearizable_read(KvQuery::Get { key: key.clone() })
                    .await
                    .unwrap();
                assert_eq!(
                    value,
                    KvQueryResponse::Value(Some(vec![expected_value])),
                    "raft cap={cap} batch={batch} node={node}"
                );
            }
        }

        // 重启跟随节点并验证其从持久化日志重放后，线性一致读与主节点保持确定性一致。
        cluster.restart_node(follower_id).await;
        tokio::time::sleep(Duration::from_millis(200)).await;
        for key in [b"direct".to_vec(), b"batch".to_vec()] {
            let replayed = cluster.engines[&follower_id]
                .linearizable_read(KvQuery::Get { key: key.clone() })
                .await
                .unwrap();
            assert_eq!(
                replayed,
                KvQueryResponse::Value(Some(vec![expected_value])),
                "raft restart replay cap={cap} key={key:?}"
            );
        }

        cluster.shutdown_all().await;
    }
}
