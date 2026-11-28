mod common;

use common::TestCluster;
use kxed_plugins::consensus::engine::raft::MAX_SNAPSHOT_BYTES;
use kxed_plugins::consensus::testing::{FaultNetwork, MemoryLogStore};
use kxed_plugins::consensus::transport::{
    AppendEntriesReq, ConsensusRpc, ConsensusRpcResponse, ConsensusTransport,
    InstallSnapshotChunkReq,
};
use kxed_plugins::consensus::{
    ClientRequestId, ConsensusConfig, ConsensusEngine, KvCommand, KvQuery, KvQueryResponse,
    KvStateMachine, LogEntry, LogStore, PeerConfig, RaftEngine, SnapshotMeta, StateMachine,
};
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;
use tokio_util::sync::CancellationToken;

const SNAPSHOT_CATCHUP_TIMEOUT: Duration = Duration::from_secs(3);

#[tokio::test]
async fn lagging_follower_catches_up_via_streaming_snapshot_and_leadership_transfer() {
    // 快照阈值 10 条，分片大小 1 KiB，迫使快照通过多个分片流式安装
    let cluster = TestCluster::start(&[1, 2, 3], 10, 1024).await;
    let leader_id = cluster
        .wait_for_leader(&[1, 2, 3], Duration::from_secs(3))
        .await;
    let isolated_node = [1, 2, 3].into_iter().find(|&id| id != leader_id).unwrap();
    let other_follower = [1, 2, 3]
        .into_iter()
        .find(|&id| id != leader_id && id != isolated_node)
        .unwrap();

    // 隔离一个 Follower，然后在多数派写入 25 条大值触发自动快照与日志清理
    cluster.network.isolate(isolated_node, &[1, 2, 3]);
    for i in 0..25u32 {
        cluster.engines[&leader_id]
            .propose(
                KvCommand::Put {
                    key: format!("snap-key-{i:02}").into_bytes(),
                    value: vec![b'A' + (i % 26) as u8; 256],
                },
                None,
            )
            .await
            .unwrap();
    }
    assert!(
        cluster.engines[&leader_id].status().last_snapshot_index >= 10,
        "leader should have compacted logs into snapshot"
    );

    // 恢复被隔离节点，验证通过流式 InstallSnapshotChunk 完成追赶
    cluster.network.heal_all();
    let deadline = tokio::time::Instant::now() + SNAPSHOT_CATCHUP_TIMEOUT;
    loop {
        if cluster.engines[&isolated_node].status().last_applied >= 25 {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "lagging follower did not catch up via snapshot"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }

    let val = cluster.engines[&isolated_node]
        .linearizable_read(KvQuery::Get {
            key: b"snap-key-24".to_vec(),
        })
        .await
        .unwrap();
    assert_eq!(val, KvQueryResponse::Value(Some(vec![b'Y'; 256])));

    // 测试 Leadership Transfer：主动将 Leader 转移给 other_follower
    cluster.engines[&leader_id]
        .transfer_leadership(Some(other_follower))
        .await
        .unwrap();

    let transferred_leader = cluster
        .wait_for_leader(&[other_follower], Duration::from_secs(3))
        .await;
    assert_eq!(transferred_leader, other_follower);

    cluster.engines[&other_follower]
        .propose(
            KvCommand::Put {
                key: b"post-transfer".to_vec(),
                value: b"ok".to_vec(),
            },
            None,
        )
        .await
        .unwrap();

    cluster.shutdown_all().await;
}

#[tokio::test]
async fn follower_heartbeat_does_not_commit_unverified_tail_and_snapshot_bounds_enforced() {
    let network = FaultNetwork::new(99);
    let store = Arc::new(MemoryLogStore::new());
    // 预先在 Follower 日志中放入：index 1 (term 1) 与未验证的旧任期脏日志 index 2 (term 1)
    let cmd1 = postcard::to_stdvec(&KvCommand::Put {
        key: b"good".to_vec(),
        value: b"v1".to_vec(),
    })
    .unwrap();
    let dirty_cmd = postcard::to_stdvec(&KvCommand::Put {
        key: b"dirty".to_vec(),
        value: b"must-not-commit".to_vec(),
    })
    .unwrap();
    store
        .append_batch(&[
            LogEntry::normal(1, 1, cmd1, None),
            LogEntry::normal(2, 1, dirty_cmd, None),
        ])
        .unwrap();

    let mut cfg = ConsensusConfig::cluster(
        2,
        SocketAddr::from(([127, 0, 0, 1], 12002)),
        vec![PeerConfig::new(
            1,
            SocketAddr::from(([127, 0, 0, 1], 12001)),
        )],
        None,
    );
    cfg.election_timeout_min = Duration::from_secs(5);
    cfg.election_timeout_max = Duration::from_secs(10);

    let follower_transport = network.transport(2);
    let leader_transport = network.transport(1);
    let stop = CancellationToken::new();
    let (engine, driver) = RaftEngine::build(
        cfg,
        KvStateMachine::new(),
        Arc::clone(&store),
        follower_transport,
        stop.clone(),
    )
    .unwrap();
    let task = tokio::spawn(async move {
        let _ = driver.run().await;
    });
    tokio::time::sleep(Duration::from_millis(30)).await;

    // 1. Leader 发送空心跳：prev_log_index=1, leader_commit=2。
    // 按 Raft Figure 2 Receiver Rule 5，Follower 只能提交到 min(leader_commit, last_new_index=1)=1，
    // 绝不可错误提交尾部未验证的脏日志 index 2。
    let resp = leader_transport
        .send_rpc(
            2,
            ConsensusRpc::AppendEntries(AppendEntriesReq {
                term: 2,
                leader_id: 1,
                prev_log_index: 1,
                prev_log_term: 1,
                entries: vec![],
                leader_commit: 2,
            }),
        )
        .await
        .unwrap();
    match resp {
        ConsensusRpcResponse::AppendEntries(ae) => {
            assert!(ae.success);
            assert_eq!(ae.match_index, 1);
        }
        other => panic!("unexpected response: {other:?}"),
    }
    assert_eq!(engine.status().commit_index, 1);
    assert_eq!(
        engine
            .local_read(KvQuery::Get {
                key: b"good".to_vec(),
            })
            .await
            .unwrap(),
        KvQueryResponse::Value(Some(b"v1".to_vec()))
    );
    assert_eq!(
        engine
            .local_read(KvQuery::Get {
                key: b"dirty".to_vec(),
            })
            .await
            .unwrap(),
        KvQueryResponse::Value(None)
    );

    // 2. 超大 size_bytes 快照元信息必须被拒绝，不触发 OOM。
    let oversize_resp = leader_transport
        .send_rpc(
            2,
            ConsensusRpc::InstallSnapshotChunk(InstallSnapshotChunkReq {
                term: 2,
                leader_id: 1,
                meta: SnapshotMeta {
                    last_included_index: 5,
                    last_included_term: 2,
                    checksum: [0u8; 32],
                    size_bytes: MAX_SNAPSHOT_BYTES + 1,
                },
                offset: 0,
                data: vec![1, 2, 3],
                done: false,
            }),
        )
        .await
        .unwrap();
    match oversize_resp {
        ConsensusRpcResponse::InstallSnapshotChunk(r) => assert!(!r.accepted),
        other => panic!("unexpected response: {other:?}"),
    }

    // 3. 在本地存在冲突后缀日志（index 3, term 1）时安装 (index=2, term=2) 快照，冲突后缀必须被截断。
    store
        .append_batch(&[LogEntry::normal(3, 1, b"stale-suffix".to_vec(), None)])
        .unwrap();
    let empty_sm = KvStateMachine::new();
    let snap_envelope = postcard::to_stdvec(&(
        empty_sm.snapshot(),
        Vec::<(ClientRequestId, Vec<u8>)>::new(),
    ))
    .unwrap();
    let snap = kxed_plugins::consensus::Snapshot::build(2, 2, snap_envelope);
    let snap_resp = leader_transport
        .send_rpc(
            2,
            ConsensusRpc::InstallSnapshotChunk(InstallSnapshotChunkReq {
                term: 2,
                leader_id: 1,
                meta: snap.meta.clone(),
                offset: 0,
                data: snap.data.clone(),
                done: true,
            }),
        )
        .await
        .unwrap();
    match snap_resp {
        ConsensusRpcResponse::InstallSnapshotChunk(r) => assert!(r.accepted),
        other => panic!("unexpected response: {other:?}"),
    }
    assert_eq!(store.last_log_id().unwrap().index, 2);
    assert_eq!(store.entry_term(3).unwrap(), None);

    stop.cancel();
    let _ = task.await;
}
