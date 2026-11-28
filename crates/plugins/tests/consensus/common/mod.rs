use kxed_plugins::consensus::testing::{FaultNetwork, InMemoryTransport, MemoryLogStore};
use kxed_plugins::consensus::{
    ConsensusConfig, ConsensusEngine, KvStateMachine, NodeId, NodeRole, PeerConfig, RaftEngine,
};
use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

pub type TestEngine = RaftEngine<KvStateMachine, MemoryLogStore, InMemoryTransport>;

pub struct TestCluster {
    pub network: Arc<FaultNetwork>,
    pub engines: HashMap<NodeId, Arc<TestEngine>>,
    stops: HashMap<NodeId, CancellationToken>,
    tasks: HashMap<NodeId, JoinHandle<()>>,
}

impl TestCluster {
    pub async fn start(
        node_ids: &[NodeId],
        snapshot_threshold: u64,
        snapshot_chunk_bytes: usize,
    ) -> Self {
        let network = FaultNetwork::new(42);
        let mut engines = HashMap::new();
        let mut stops = HashMap::new();
        let mut tasks = HashMap::new();

        for &id in node_ids {
            let peers: Vec<PeerConfig> = node_ids
                .iter()
                .copied()
                .filter(|&other| other != id)
                .map(|other| {
                    PeerConfig::new(
                        other,
                        SocketAddr::from(([127, 0, 0, 1], 10000 + other as u16)),
                    )
                })
                .collect();
            let mut cfg = ConsensusConfig::cluster(
                id,
                SocketAddr::from(([127, 0, 0, 1], 10000 + id as u16)),
                peers,
                None,
            );
            cfg.heartbeat_interval = Duration::from_millis(30);
            cfg.election_timeout_min = Duration::from_millis(100);
            cfg.election_timeout_max = Duration::from_millis(200);
            cfg.rpc_timeout = Duration::from_millis(300);
            cfg.proposal_timeout = Duration::from_millis(1200);
            cfg.snapshot_threshold = snapshot_threshold;
            cfg.snapshot_chunk_bytes = snapshot_chunk_bytes;

            let store = Arc::new(MemoryLogStore::new());
            let transport = network.transport(id);
            let stop = CancellationToken::new();
            let (engine, driver) =
                RaftEngine::build(cfg, KvStateMachine::new(), store, transport, stop.clone())
                    .unwrap();
            let task = tokio::spawn(async move {
                let _ = driver.run().await;
            });

            engines.insert(id, engine);
            stops.insert(id, stop);
            tasks.insert(id, task);
        }

        Self {
            network,
            engines,
            stops,
            tasks,
        }
    }

    pub async fn wait_for_leader(&self, candidates: &[NodeId], timeout: Duration) -> NodeId {
        let deadline = tokio::time::Instant::now() + timeout;
        loop {
            for &id in candidates {
                if let Some(engine) = self.engines.get(&id) {
                    let st = engine.status();
                    if st.role == NodeRole::Leader {
                        return id;
                    }
                }
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "timed out waiting for leader among {candidates:?}"
            );
            tokio::time::sleep(Duration::from_millis(15)).await;
        }
    }

    pub async fn shutdown_all(mut self) {
        for (_, stop) in self.stops.drain() {
            stop.cancel();
        }
        for (_, task) in self.tasks.drain() {
            let _ = task.await;
        }
    }
}
