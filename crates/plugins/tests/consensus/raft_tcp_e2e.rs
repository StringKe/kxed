use kxed_core::SecretString;
use kxed_plugins::consensus::{
    ConsensusConfig, ConsensusEngine, ConsensusRpc, ConsensusTransport, FileWalLogStore, KvCommand,
    KvQuery, KvQueryResponse, KvStateMachine, NodeId, NodeRole, PeerConfig, RaftEngine,
    TcpConsensusTransport,
};
use std::collections::HashMap;
use std::net::{SocketAddr, TcpListener};
use std::sync::Arc;
use std::time::Duration;
use tempfile::TempDir;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

type TcpRaftEngine = RaftEngine<KvStateMachine, FileWalLogStore, TcpConsensusTransport>;

const RESTART_CATCHUP_TIMEOUT: Duration = Duration::from_secs(5);

fn reserve_local_addr() -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.local_addr().unwrap()
}

struct NodeRuntime {
    engine: Arc<TcpRaftEngine>,
    stop: CancellationToken,
    task: JoinHandle<()>,
}

fn spawn_tcp_node(
    id: NodeId,
    addrs: &HashMap<NodeId, SocketAddr>,
    dir: &std::path::Path,
    psk: &SecretString,
) -> NodeRuntime {
    let peers: Vec<PeerConfig> = addrs
        .iter()
        .filter(|&(&other, _)| other != id)
        .map(|(&other, &addr)| PeerConfig::new(other, addr))
        .collect();
    let peer_map: HashMap<NodeId, SocketAddr> = peers.iter().map(|p| (p.id, p.addr)).collect();

    let mut cfg = ConsensusConfig::cluster(id, addrs[&id], peers, Some(dir.to_path_buf()));
    cfg.psk = Some(psk.clone());
    cfg.heartbeat_interval = Duration::from_millis(40);
    cfg.election_timeout_min = Duration::from_millis(140);
    cfg.election_timeout_max = Duration::from_millis(280);
    cfg.rpc_timeout = Duration::from_millis(500);
    cfg.proposal_timeout = Duration::from_secs(2);

    let store = Arc::new(FileWalLogStore::open(dir).unwrap());
    let transport = Arc::new(
        TcpConsensusTransport::new(id, addrs[&id], peer_map, psk, cfg.rpc_timeout).unwrap(),
    );
    let stop = CancellationToken::new();
    let (engine, driver) =
        RaftEngine::build(cfg, KvStateMachine::new(), store, transport, stop.clone()).unwrap();
    let task = tokio::spawn(async move {
        let _ = driver.run().await;
    });

    NodeRuntime { engine, stop, task }
}

async fn wait_for_tcp_leader(nodes: &HashMap<NodeId, NodeRuntime>, timeout: Duration) -> NodeId {
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        for (&id, rt) in nodes {
            if rt.engine.status().role == NodeRole::Leader {
                return id;
            }
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for tcp raft leader"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test]
async fn three_node_tcp_wal_e2e_and_node_restart_recovery() {
    let dirs: HashMap<NodeId, TempDir> = [1, 2, 3]
        .into_iter()
        .map(|id| (id, TempDir::new().unwrap()))
        .collect();
    let addrs: HashMap<NodeId, SocketAddr> = [1, 2, 3]
        .into_iter()
        .map(|id| (id, reserve_local_addr()))
        .collect();
    let psk = SecretString::from("cluster-secret-key-2026");

    let mut nodes: HashMap<NodeId, NodeRuntime> = [1, 2, 3]
        .into_iter()
        .map(|id| (id, spawn_tcp_node(id, &addrs, dirs[&id].path(), &psk)))
        .collect();

    let leader_id = wait_for_tcp_leader(&nodes, Duration::from_secs(5)).await;
    let follower_id = [1, 2, 3].into_iter().find(|&id| id != leader_id).unwrap();

    // 验证空 PSK 在构造期被拒绝
    assert!(
        TcpConsensusTransport::new(
            99,
            reserve_local_addr(),
            HashMap::from([(leader_id, addrs[&leader_id])]),
            &SecretString::from(""),
            Duration::from_millis(500),
        )
        .is_err()
    );

    // 验证错误 PSK 被拒绝
    let rogue_transport = TcpConsensusTransport::new(
        99,
        reserve_local_addr(),
        HashMap::from([(leader_id, addrs[&leader_id])]),
        &SecretString::from("wrong-secret"),
        Duration::from_millis(500),
    )
    .unwrap();
    let rogue_res = rogue_transport
        .send_rpc(
            leader_id,
            ConsensusRpc::ReadIndex(kxed_plugins::consensus::transport::ReadIndexReq { from: 99 }),
        )
        .await;
    assert!(rogue_res.is_err(), "wrong PSK must be rejected");

    // 验证即使使用正确 PSK，未知 NodeId 伪造的 RPC 也会被对端身份校验拒绝
    let spoofed_node_transport = TcpConsensusTransport::new(
        99,
        reserve_local_addr(),
        HashMap::from([(leader_id, addrs[&leader_id])]),
        &psk,
        Duration::from_millis(500),
    )
    .unwrap();
    let spoofed_res = spoofed_node_transport
        .send_rpc(
            leader_id,
            ConsensusRpc::ReadIndex(kxed_plugins::consensus::transport::ReadIndexReq { from: 99 }),
        )
        .await;
    assert!(
        spoofed_res.is_err(),
        "unknown peer node_id must be rejected even with matching PSK"
    );

    // 批量提交写入
    let batch = vec![
        (
            KvCommand::Put {
                key: b"acct:1".to_vec(),
                value: b"1000".to_vec(),
            },
            None,
        ),
        (
            KvCommand::Put {
                key: b"acct:2".to_vec(),
                value: b"2000".to_vec(),
            },
            None,
        ),
    ];
    nodes[&leader_id].engine.propose_batch(batch).await.unwrap();

    // 停止 follower_id（模拟节点重启）
    let stopped = nodes.remove(&follower_id).unwrap();
    stopped.stop.cancel();
    let _ = stopped.task.await;
    stopped.engine.shutdown().await.unwrap();

    // 停机期间在剩余 2 节点上继续提交新数据
    nodes[&leader_id]
        .engine
        .propose(
            KvCommand::Put {
                key: b"acct:3".to_vec(),
                value: b"3000".to_vec(),
            },
            None,
        )
        .await
        .unwrap();

    // 从原 WAL 目录重启 follower_id，验证恢复历史状态并追赶停机期间的新数据
    let restarted = spawn_tcp_node(follower_id, &addrs, dirs[&follower_id].path(), &psk);
    nodes.insert(follower_id, restarted);

    let deadline = tokio::time::Instant::now() + RESTART_CATCHUP_TIMEOUT;
    loop {
        if let Ok(KvQueryResponse::Value(Some(v))) = nodes[&follower_id]
            .engine
            .linearizable_read(KvQuery::Get {
                key: b"acct:3".to_vec(),
            })
            .await
        {
            assert_eq!(v, b"3000");
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "restarted node did not catch up over tcp"
        );
        tokio::time::sleep(Duration::from_millis(30)).await;
    }

    let recovered_old = nodes[&follower_id]
        .engine
        .linearizable_read(KvQuery::Get {
            key: b"acct:1".to_vec(),
        })
        .await
        .unwrap();
    assert_eq!(
        recovered_old,
        KvQueryResponse::Value(Some(b"1000".to_vec()))
    );

    for (_, rt) in nodes {
        rt.stop.cancel();
        let _ = rt.task.await;
    }
}
