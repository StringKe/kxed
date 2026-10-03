use crate::auth::AuthKey;
use crate::config::FabricConfig;
use crate::placement::MemberFacts;
use crate::types::{NodeCapabilities, NodeId, MAX_NODES};
use crate::TaskAdmissionGates;
use chitchat::{
    spawn_chitchat, Chitchat, ChitchatConfig, ChitchatHandle, ChitchatId, FailureDetectorConfig,
    NodeState, ProtocolVersion,
};
use parking_lot::Mutex;
use std::collections::BTreeMap;
use std::future::Future;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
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
    self_id: ChitchatId,
    cluster_id: String,
    auth: Option<AuthKey>,
    auth_rejects: Arc<AtomicU64>,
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
            phi_threshold: cfg.detector.phi_threshold,
            sampling_window_size: 1000,
            max_interval: cfg.detector.max_interval(),
            initial_interval: cfg.detector.initial_interval(),
            dead_node_grace_period: cfg.detector.dead_node_grace,
        };
        let auth = cfg.psk.as_ref().map(AuthKey::from_secret);
        let cluster_id = gossip_cluster_id(&cfg.cluster_id, auth.as_ref());
        let auth_rejects = Arc::new(AtomicU64::new(0));
        let liveness = liveness_predicate(auth.clone(), cluster_id.clone(), auth_rejects.clone());
        let config = ChitchatConfig {
            chitchat_id,
            cluster_id: cluster_id.clone(),
            gossip_interval: cfg.detector.gossip_interval,
            listen_addr: gossip_listen,
            // hostname seed 由 seed_refresh_loop 解析，避免 chitchat 在 boot 中同步查 DNS。
            seed_nodes: cfg
                .seeds
                .iter()
                .filter(|seed| seed.parse::<SocketAddr>().is_ok())
                .cloned()
                .collect(),
            failure_detector_config: fd,
            marked_for_deletion_grace_period: Duration::from_secs(15 * 60),
            catchup_callback: None,
            extra_liveness_predicate: Some(liveness),
            protocol_version: ProtocolVersion::V0,
        };
        let self_id = config.chitchat_id.clone();
        let kvs = [
            (key::FABRIC_ADDR, cfg.cluster_advertise.to_string()),
            (key::CAPABILITIES, capability_gossip_value(cfg.capabilities)),
            (key::QUEUE_DEPTH, "0".to_string()),
            (key::CONN_COUNT, "0".to_string()),
            (key::ACCEPTING, accepting.to_string()),
            (key::TASK_GATES, task_gate_gossip_value(task_gates)),
        ]
        .into_iter()
        .map(|(key, value)| {
            (
                key.to_string(),
                auth::seal(auth.as_ref(), &cluster_id, &self_id, key, &value),
            )
        })
        .collect();
        let transport = GossipTransport {
            key: auth.clone(),
            configured: cfg.cluster_id.clone(),
            derived: cluster_id.clone(),
            rejects: auth_rejects.clone(),
        };
        let handle = spawn_chitchat(config, kvs, &transport).await?;
        let state = handle.chitchat();
        let live_nodes = state.lock().await.live_nodes_watcher();
        let termination = Box::pin(handle.termination_watcher());
        Ok((
            Self {
                handle: Mutex::new(Some(handle)),
                state,
                live_nodes,
                node_id: cfg.node_id,
                self_id,
                cluster_id,
                auth,
                auth_rejects,
            },
            termination,
        ))
    }

    /// 统计每个有效 logical node，但只保留最小的有界 projection。
    pub fn live_peers(&self) -> LivePeerSnapshot {
        let auth = self.gossip_auth();
        let live_nodes = self.live_nodes.borrow();
        let mut newest = None::<LivePeer>;
        let mut peers = Vec::with_capacity(MAX_NODES);
        let mut observed_nodes = 1usize;
        for (id, state) in live_nodes.iter() {
            let Some(candidate) = parse_live_peer(auth, id, state) else {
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
            auth_rejects: self.auth_rejects.load(Ordering::Relaxed),
        }
    }

    fn gossip_auth(&self) -> auth::GossipAuth<'_> {
        auth::GossipAuth {
            key: self.auth.as_ref(),
            cluster_id: &self.cluster_id,
        }
    }

    pub async fn set_kv(&self, key: &str, value: &str) {
        let sealed = auth::seal(
            self.auth.as_ref(),
            &self.cluster_id,
            &self.self_id,
            key,
            value,
        );
        self.state.lock().await.self_node_state().set(key, sealed);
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
    /// 对端是否接纳新的 dispatch 与 Task 执行路由；drain 开始即为 false，不影响 Resident 放置。
    /// 旧版本进程不发这个 key，缺失按 true 读，否则滚动升级会把旧进程全部踢出执行候选。
    pub work_intake: bool,
    /// 对端发布的放置视图指纹（`placement::projection_digest`）。缺失或格式错误
    /// 记为 `None`：它永远不与本机一致，但不因此丢弃整条 peer。
    pub placement_view: Option<u64>,
    /// 对端报告为静默（`PLACEMENT_PROBE_SILENCE` 以上收不到其放置探针）的成员，升序。
    /// 缺失或格式错误记为空：旧版本进程不发这个 key，不能因此丢弃整条 peer。
    pub placement_silent: Vec<NodeId>,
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
    /// 配置了 PSK 时，被 kv MAC 校验拒绝的 logical node 累计数。
    pub auth_rejects: u64,
}

/// PSK 派生后缀让密钥不一致的 Syn 可被识别并计数。
pub(crate) fn gossip_cluster_id(cluster_id: &str, key: Option<&AuthKey>) -> String {
    match key {
        Some(key) => {
            let mac = key.compute_mac(cluster_id.as_bytes());
            let suffix = const_hex::encode(&mac[..PSK_SUFFIX_HEX / 2]);
            format!("{cluster_id}:{suffix}")
        }
        None => cluster_id.to_owned(),
    }
}

fn retain_peer(peer: LivePeer, peers: &mut Vec<LivePeer>) {
    if peers.len() < MAX_NODES {
        peers.push(peer);
    }
}

mod auth;
mod gossip_values;
#[cfg(test)]
mod tests;
mod transport;

use auth::liveness_predicate;
#[cfg(test)]
pub(crate) use gossip_values::parse_capabilities;
use gossip_values::parse_live_peer;
pub(crate) use gossip_values::{
    capability_gossip_value, key, placement_silent_gossip_value, placement_view_gossip_value,
    task_gate_gossip_value,
};
use transport::{GossipTransport, PSK_SUFFIX_HEX};
