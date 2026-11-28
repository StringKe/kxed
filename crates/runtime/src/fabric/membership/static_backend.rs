use super::{retain_peer, LivePeer, LivePeerSnapshot, MembershipBackend};
use crate::fabric::config::FabricSettings;
use crate::fabric::types::{NodeId, ProcessCapabilities, MAX_NODES};
use crate::fabric::TaskAdmissionGates;
use async_trait::async_trait;
use parking_lot::RwLock;
use std::collections::{BTreeMap, BTreeSet};
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};

/// `StaticMembership` 的静态对端描述，无需 UDP gossip 即可直接建立 Fabric TCP 会话。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StaticPeer {
    pub id: NodeId,
    pub generation: u64,
    pub fabric_addr: SocketAddr,
    pub gossip_addr: Option<SocketAddr>,
    pub capabilities: ProcessCapabilities,
    pub accepting: bool,
    pub task_gates: TaskAdmissionGates,
    pub resident_hosting: bool,
    pub work_intake: bool,
}

impl StaticPeer {
    pub fn new(id: NodeId, fabric_addr: SocketAddr) -> Self {
        Self {
            id,
            generation: 1,
            fabric_addr,
            gossip_addr: None,
            capabilities: ProcessCapabilities::ALL,
            accepting: true,
            task_gates: TaskAdmissionGates::OPEN,
            resident_hosting: false,
            work_intake: true,
        }
    }

    pub fn with_generation(mut self, generation: u64) -> Self {
        self.generation = generation.max(1);
        self
    }

    pub fn with_capabilities(mut self, capabilities: ProcessCapabilities) -> Self {
        self.capabilities = capabilities;
        self
    }

    pub fn with_accepting(mut self, accepting: bool) -> Self {
        self.accepting = accepting;
        self
    }

    pub fn with_task_gates(mut self, task_gates: TaskAdmissionGates) -> Self {
        self.task_gates = task_gates;
        self
    }

    pub fn with_resident_hosting(mut self, resident_hosting: bool) -> Self {
        self.resident_hosting = resident_hosting;
        self
    }

    pub fn with_work_intake(mut self, work_intake: bool) -> Self {
        self.work_intake = work_intake;
        self
    }

    pub fn with_gossip_addr(mut self, gossip_addr: SocketAddr) -> Self {
        self.gossip_addr = Some(gossip_addr);
        self
    }

    fn into_live_peer(self) -> LivePeer {
        LivePeer {
            id: self.id,
            generation: self.generation.max(1),
            gossip_addr: self.gossip_addr.unwrap_or(self.fabric_addr),
            fabric_addr: self.fabric_addr,
            capabilities: self.capabilities,
            accepting: self.accepting,
            task_gates: self.task_gates,
            queue_depth: 0,
            conn_count: 0,
            resident_hosting: self.resident_hosting,
            work_intake: self.work_intake,
            placement_view: None,
            placement_silent: Vec::new(),
            cluster_consistent: None,
        }
    }
}

/// 固定节点列表 + 无 UDP 的成员面后端，适用于禁 UDP 的受限网络、StatefulSet 与单测。
pub struct StaticMembership {
    node_id: NodeId,
    peers: RwLock<BTreeMap<NodeId, LivePeer>>,
    local_kvs: RwLock<BTreeMap<String, String>>,
    hinted_peers: RwLock<BTreeSet<SocketAddr>>,
    closed: AtomicBool,
}

impl StaticMembership {
    pub fn new(local_id: NodeId, peers: impl IntoIterator<Item = StaticPeer>) -> Self {
        let mut map = BTreeMap::new();
        for peer in peers {
            if peer.id != local_id {
                map.insert(peer.id, peer.into_live_peer());
            }
        }
        Self {
            node_id: local_id,
            peers: RwLock::new(map),
            local_kvs: RwLock::new(BTreeMap::new()),
            hinted_peers: RwLock::new(BTreeSet::new()),
            closed: AtomicBool::new(false),
        }
    }

    pub fn from_settings(cfg: &FabricSettings) -> Self {
        Self::new(cfg.node_id, cfg.static_peers.iter().cloned())
    }

    pub fn upsert_peer(&self, peer: StaticPeer) {
        if peer.id == self.node_id {
            return;
        }
        self.peers.write().insert(peer.id, peer.into_live_peer());
    }

    pub fn remove_peer(&self, id: NodeId) -> Option<LivePeer> {
        self.peers.write().remove(&id)
    }

    pub fn set_peers(&self, peers: impl IntoIterator<Item = StaticPeer>) {
        let mut map = BTreeMap::new();
        for peer in peers {
            if peer.id != self.node_id {
                map.insert(peer.id, peer.into_live_peer());
            }
        }
        *self.peers.write() = map;
    }

    pub fn local_kv(&self, key: &str) -> Option<String> {
        self.local_kvs.read().get(key).cloned()
    }

    pub fn hinted_peers(&self) -> Vec<SocketAddr> {
        self.hinted_peers.read().iter().copied().collect()
    }

    pub fn is_closed(&self) -> bool {
        self.closed.load(Ordering::Acquire)
    }
}

#[async_trait]
impl MembershipBackend for StaticMembership {
    fn name(&self) -> &'static str {
        "static"
    }

    fn local_id(&self) -> NodeId {
        self.node_id
    }

    fn live_peers(&self) -> LivePeerSnapshot {
        if self.closed.load(Ordering::Acquire) {
            return LivePeerSnapshot {
                peers: Vec::new(),
                observed_nodes: 1,
                gossip_stats: None,
            };
        }
        let guard = self.peers.read();
        let mut peers = Vec::with_capacity(guard.len().min(MAX_NODES));
        for peer in guard.values() {
            retain_peer(peer.clone(), &mut peers);
        }
        LivePeerSnapshot {
            peers,
            observed_nodes: 1 + guard.len(),
            gossip_stats: None,
        }
    }

    fn supports_ephemeral_kv(&self) -> bool {
        false
    }

    async fn set_kv(&self, key: &str, value: &str) {
        if self.closed.load(Ordering::Acquire) {
            return;
        }
        self.local_kvs
            .write()
            .insert(key.to_owned(), value.to_owned());
    }

    async fn hint_peer(&self, addr: SocketAddr) -> anyhow::Result<()> {
        if self.closed.load(Ordering::Acquire) {
            return Err(anyhow::anyhow!("static membership backend is closed"));
        }
        self.hinted_peers.write().insert(addr);
        Ok(())
    }

    async fn shutdown_by(&self, _deadline: std::time::Instant) -> (anyhow::Result<()>, bool) {
        self.closed.store(true, Ordering::Release);
        (Ok(()), true)
    }

    async fn shutdown(&self) -> anyhow::Result<()> {
        self.closed.store(true, Ordering::Release);
        Ok(())
    }

    fn abort(&self) {
        self.closed.store(true, Ordering::Release);
    }
}
