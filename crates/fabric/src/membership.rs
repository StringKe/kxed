use crate::config::FabricConfig;
use crate::placement::MemberFacts;
use crate::types::{NodeCapabilities, NodeId, MAX_NODES};
use crate::TaskAdmissionGates;
use chitchat::transport::UdpTransport;
use chitchat::{
    spawn_chitchat, Chitchat, ChitchatConfig, ChitchatHandle, ChitchatId, FailureDetectorConfig,
    NodeState, ProtocolVersion,
};
use parking_lot::Mutex;
use std::collections::{BTreeMap, HashMap};
use std::future::Future;
use std::net::SocketAddr;
use std::pin::Pin;
use std::str::FromStr;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{watch, Mutex as TokioMutex};

pub type MembershipTermination = Pin<Box<dyn Future<Output = anyhow::Result<()>> + Send + 'static>>;

/// 同时持有 chitchat task 和单独 clone 的 state view。
pub struct Membership {
    handle: Mutex<Option<ChitchatHandle>>,
    state: Arc<TokioMutex<Chitchat>>,
    live_nodes: watch::Receiver<BTreeMap<ChitchatId, NodeState>>,
    pub node_id: NodeId,
}

impl Membership {
    pub async fn spawn(
        cfg: &FabricConfig,
        gossip_listen: SocketAddr,
        accepting: bool,
        task_gates: TaskAdmissionGates,
    ) -> anyhow::Result<(Self, MembershipTermination)> {
        let chitchat_id = ChitchatId::new(cfg.node_id.hex(), cfg.generation, cfg.gossip_advertise);
        let fd = FailureDetectorConfig {
            phi_threshold: 8.0,
            sampling_window_size: 1000,
            max_interval: Duration::from_secs(5),
            initial_interval: Duration::from_millis(500),
            dead_node_grace_period: Duration::from_secs(3600),
        };
        let cluster_id = match cfg.psk.as_ref() {
            Some(secret) => {
                let key = crate::auth::AuthKey::from_secret(secret);
                let mac = key.compute_mac(cfg.cluster_id.as_bytes());
                let mut suffix = String::with_capacity(16);
                for b in &mac[..8] {
                    use std::fmt::Write;
                    let _ = write!(suffix, "{b:02x}");
                }
                format!("{}:{suffix}", cfg.cluster_id)
            }
            None => cfg.cluster_id.clone(),
        };
        let config = ChitchatConfig {
            chitchat_id,
            cluster_id,
            gossip_interval: Duration::from_millis(500),
            listen_addr: gossip_listen,
            seed_nodes: cfg.seeds.clone(),
            failure_detector_config: fd,
            marked_for_deletion_grace_period: Duration::from_secs(15 * 60),
            catchup_callback: None,
            extra_liveness_predicate: Some(Box::new(|state| {
                state
                    .get("fabric_addr")
                    .and_then(|addr| SocketAddr::from_str(addr).ok())
                    .map(|addr| !addr.ip().is_unspecified() && !addr.ip().is_multicast())
                    .unwrap_or(false)
            })),
            protocol_version: ProtocolVersion::V0,
        };
        let kvs = vec![
            ("fabric_addr".to_string(), cfg.cluster_advertise.to_string()),
            (
                "capabilities".to_string(),
                capability_gossip_value(cfg.capabilities),
            ),
            ("queue_depth".to_string(), "0".to_string()),
            ("conn_count".to_string(), "0".to_string()),
            ("accepting".to_string(), accepting.to_string()),
            ("task_gates".to_string(), task_gate_gossip_value(task_gates)),
        ];
        let handle = spawn_chitchat(config, kvs, &UdpTransport).await?;
        let state = handle.chitchat();
        let live_nodes = state.lock().await.live_nodes_watcher();
        let termination = Box::pin(handle.termination_watcher());
        Ok((
            Self {
                handle: Mutex::new(Some(handle)),
                state,
                live_nodes,
                node_id: cfg.node_id,
            },
            termination,
        ))
    }

    /// 统计每个有效 logical node，但只保留最小的有界 projection。
    pub fn live_peers(&self) -> LivePeerSnapshot {
        let live_nodes = self.live_nodes.borrow();
        let mut newest = None::<LivePeer>;
        let mut peers = Vec::with_capacity(MAX_NODES);
        let mut observed_nodes = 1usize;
        for (id, state) in live_nodes.iter() {
            let Some(candidate) = parse_live_peer(id, state) else {
                continue;
            };
            if candidate.id == self.node_id {
                continue;
            }
            match newest.as_mut() {
                Some(current) if current.id == candidate.id => {
                    if candidate.generation > current.generation {
                        *current = candidate;
                    }
                }
                Some(_) => {
                    retain_peer(newest.replace(candidate).expect("live peer"), &mut peers);
                    observed_nodes += 1;
                }
                None => newest = Some(candidate),
            }
        }
        if let Some(candidate) = newest {
            retain_peer(candidate, &mut peers);
            observed_nodes += 1;
        }
        LivePeerSnapshot {
            peers,
            observed_nodes,
        }
    }

    pub async fn set_kv(&self, key: &str, value: &str) {
        self.state.lock().await.self_node_state().set(key, value);
    }

    pub async fn gossip(&self, addr: SocketAddr) -> anyhow::Result<()> {
        self.handle
            .lock()
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("chitchat handle is closed"))?
            .gossip(addr)
    }

    pub async fn shutdown(&self) -> anyhow::Result<()> {
        let handle = self.handle.lock().take().map(OwnedChitchat::new);
        if let Some(handle) = handle {
            handle.shutdown().await?;
        }
        Ok(())
    }

    pub(crate) async fn shutdown_by(
        &self,
        deadline: std::time::Instant,
    ) -> (anyhow::Result<()>, bool) {
        let handle = self.handle.lock().take().map(OwnedChitchat::new);
        match handle {
            Some(handle) => handle.shutdown_until(deadline).await,
            None => (Ok(()), true),
        }
    }

    pub fn abort(&self) {
        if let Some(handle) = self.handle.lock().take() {
            handle.abort();
        }
    }
}

impl Drop for Membership {
    fn drop(&mut self) {
        if let Some(handle) = self.handle.get_mut().take() {
            handle.abort();
        }
    }
}

struct OwnedChitchat {
    handle: Option<ChitchatHandle>,
}

impl OwnedChitchat {
    fn new(handle: ChitchatHandle) -> Self {
        Self {
            handle: Some(handle),
        }
    }

    async fn shutdown(mut self) -> anyhow::Result<()> {
        let handle = self.handle.as_ref().expect("owned chitchat handle");
        let _ = handle.initiate_shutdown();
        let termination = handle.termination_watcher().await;
        let joined = self
            .handle
            .take()
            .expect("owned chitchat handle")
            .shutdown()
            .await;
        joined.and(termination)
    }

    async fn shutdown_until(mut self, deadline: std::time::Instant) -> (anyhow::Result<()>, bool) {
        let handle = self.handle.as_ref().expect("owned chitchat handle");
        let _ = handle.initiate_shutdown();
        let termination =
            tokio::time::timeout_at(deadline.into(), handle.termination_watcher()).await;
        if termination.is_err() {
            handle.abort();
        }
        let joined = self
            .handle
            .take()
            .expect("owned chitchat handle")
            .shutdown()
            .await;
        match termination {
            Ok(termination) => (joined.and(termination), true),
            Err(_) => (Ok(()), false),
        }
    }
}

impl Drop for OwnedChitchat {
    fn drop(&mut self) {
        if let Some(handle) = &self.handle {
            handle.abort();
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LivePeer {
    pub id: NodeId,
    pub generation: u64,
    pub gossip_addr: SocketAddr,
    pub fabric_addr: SocketAddr,
    pub capabilities: NodeCapabilities,
    pub accepting: bool,
    pub task_gates: TaskAdmissionGates,
    pub queue_depth: u32,
    pub conn_count: u64,
    /// Resident 放置候选资格位，来自 gossip kv。旧版本进程不发这个 key，
    /// 缺失时必须默认 false 而不是丢弃整条 peer（纯增量兼容）。
    pub resident_hosting: bool,
    /// 对端发布的放置视图指纹（`placement::projection_digest`）。缺失或格式错误
    /// 记为 `None`：它永远不与本机一致，但不因此丢弃整条 peer。
    pub placement_view: Option<u64>,
}

impl LivePeer {
    /// 本 peer 参与视图指纹计算的事实子集。
    pub fn facts(&self) -> MemberFacts {
        MemberFacts {
            node: self.id,
            generation: self.generation,
            accepting: self.accepting,
            task_gates: self.task_gates,
            capabilities: self.capabilities,
            resident_hosting: self.resident_hosting,
        }
    }
}

pub struct LivePeerSnapshot {
    pub peers: Vec<LivePeer>,
    pub observed_nodes: usize,
}

fn parse_live_peer(id: &ChitchatId, state: &NodeState) -> Option<LivePeer> {
    let node = parse_hex_node(&id.node_id)?;
    let fabric_addr = state
        .get("fabric_addr")
        .and_then(|value| SocketAddr::from_str(value).ok())
        .filter(|addr| !addr.ip().is_unspecified() && !addr.ip().is_multicast())?;
    let capabilities = state.get("capabilities").and_then(parse_capabilities)?;
    let task_gates = state.get("task_gates").and_then(parse_task_gates)?;
    Some(LivePeer {
        id: node,
        generation: id.generation_id,
        gossip_addr: id.gossip_advertise_addr,
        fabric_addr,
        capabilities,
        accepting: state.get("accepting") == Some("true"),
        task_gates,
        queue_depth: state
            .get("queue_depth")
            .and_then(|value| value.parse().ok())
            .unwrap_or(0),
        conn_count: state
            .get("conn_count")
            .and_then(|value| value.parse().ok())
            .unwrap_or(0),
        resident_hosting: state.get("resident_hosting") == Some("true"),
        placement_view: state.get("placement_view").and_then(parse_placement_view),
    })
}

fn retain_peer(peer: LivePeer, peers: &mut Vec<LivePeer>) {
    if peers.len() < MAX_NODES {
        peers.push(peer);
    }
}

fn parse_hex_node(value: &str) -> Option<NodeId> {
    (!value.bytes().any(|byte| byte.is_ascii_uppercase()))
        .then(|| NodeId::from_hex(value))
        .flatten()
}

mod gossip_values;
#[cfg(test)]
mod tests;

pub(crate) use gossip_values::{
    capability_gossip_value, parse_capabilities, parse_placement_view, parse_task_gates,
    placement_view_gossip_value, task_gate_gossip_value,
};

#[allow(dead_code)]
pub struct MemMembership {
    pub peers: TokioMutex<HashMap<NodeId, LivePeer>>,
}
