use kxed::config::SecretString;
use kxed::plugins::consensus::{
    ConsensusConfig, ConsensusHandle, ConsensusPlugin, NodeId, NodeRole, PeerConfig,
};
use kxed::testing::{PluginHarness, RunningPluginHarness};
use kxed_example_consensus_ledger::ledger::{
    AccountView, LedgerQuery, LedgerQueryResponse, LedgerStateMachine,
};
use std::collections::HashMap;
use std::net::{SocketAddr, TcpListener};
use std::path::Path;
use std::time::Duration;

pub fn reserve_local_addr() -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind ephemeral port");
    listener.local_addr().expect("read local addr")
}

pub struct ClusterNode {
    pub harness: RunningPluginHarness,
    pub handle: ConsensusHandle<LedgerStateMachine>,
}

pub async fn boot_cluster_node(
    node_id: NodeId,
    addrs: &HashMap<NodeId, SocketAddr>,
    data_dir: &Path,
    snapshot_threshold: u64,
) -> ClusterNode {
    let peers: Vec<PeerConfig> = addrs
        .iter()
        .filter(|(&other, _)| other != node_id)
        .map(|(&other, &addr)| PeerConfig::new(other, addr))
        .collect();

    let mut cfg = ConsensusConfig::cluster(
        node_id,
        addrs[&node_id],
        peers,
        Some(data_dir.to_path_buf()),
    );
    cfg.psk = Some(SecretString::from("ledger-cluster-test-psk"));
    cfg.heartbeat_interval = Duration::from_millis(40);
    cfg.election_timeout_min = Duration::from_millis(140);
    cfg.election_timeout_max = Duration::from_millis(280);
    cfg.rpc_timeout = Duration::from_millis(500);
    cfg.proposal_timeout = Duration::from_secs(3);
    cfg.snapshot_threshold = snapshot_threshold;

    let harness = PluginHarness::new()
        .plugin(ConsensusPlugin::new(LedgerStateMachine::new()).with_config(cfg))
        .boot()
        .await
        .expect("boot consensus ledger node");
    let handle = harness
        .require_state::<ConsensusHandle<LedgerStateMachine>>()
        .expect("consensus handle bound")
        .as_ref()
        .clone();

    ClusterNode { harness, handle }
}

pub async fn wait_for_leader(
    nodes: &HashMap<NodeId, ClusterNode>,
    exclude: Option<NodeId>,
    timeout: Duration,
) -> NodeId {
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        for (&id, node) in nodes {
            if Some(id) == exclude {
                continue;
            }
            if let Ok(status) = node.handle.status() {
                if status.role == NodeRole::Leader {
                    return id;
                }
            }
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for raft leader"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

pub async fn lookup_account_linearizable(
    handle: &ConsensusHandle<LedgerStateMachine>,
    id: u64,
) -> Option<AccountView> {
    match handle
        .read(LedgerQuery::LookupAccount { id })
        .await
        .expect("linearizable lookup account")
    {
        LedgerQueryResponse::Account(acc) => acc,
        other => panic!("unexpected query response: {other:?}"),
    }
}
