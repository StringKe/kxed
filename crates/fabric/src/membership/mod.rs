use crate::auth::FabricKeyring;
use crate::config::FabricSettings;
use crate::placement::MemberFacts;
use crate::types::{NodeId, ProcessCapabilities, MAX_NODES};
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
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{watch, Mutex as TokioMutex};

/// 重放窗口表项在 `dead_node_grace` 之后再留的时间：表项逐出前 chitchat 已删掉对应成员。
pub(crate) const REPLAY_RETENTION_MARGIN: Duration = Duration::from_secs(600);

pub type MembershipTermination = Pin<Box<dyn Future<Output = anyhow::Result<()>> + Send + 'static>>;

/// 同时持有 chitchat task 和单独 clone 的 state view。
pub struct Membership {
    handle: Mutex<Option<ChitchatHandle>>,
    state: Arc<TokioMutex<Chitchat>>,
    live_nodes: watch::Receiver<BTreeMap<ChitchatId, NodeState>>,
    pub node_id: NodeId,
    gossip_auth: Arc<GossipAuthCounters>,
}

impl Membership {
    pub async fn spawn(
        cfg: &FabricSettings,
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
        let keys = GossipKeys::new(
            &FabricKeyring::for_config(cfg.psk.as_ref()),
            &cfg.cluster_id,
        );
        let gossip_auth = Arc::new(GossipAuthCounters::default());
        let config = ChitchatConfig {
            chitchat_id,
            cluster_id: cfg.cluster_id.clone(),
            extra_cluster_ids: Default::default(),
            gossip_interval: cfg.detector.gossip_interval,
            listen_addr: gossip_listen,
            // hostname seed 由 seed_refresh_loop 解析，避免 chitchat 在 boot 中同步查 DNS；字面量本机地址在共享配置文件中跳过。
            seed_nodes: cfg
                .seeds
                .iter()
                .filter(|seed| {
                    seed.parse::<SocketAddr>()
                        .is_ok_and(|addr| addr != cfg.gossip_advertise)
                })
                .cloned()
                .collect(),
            failure_detector_config: fd,
            marked_for_deletion_grace_period: cfg.detector.deletion_grace,
            catchup_callback: None,
            extra_liveness_predicate: Some(Box::new(gossip_liveness)),
            protocol_version: ProtocolVersion::V0,
        };
        let kvs = [
            (key::FABRIC_ADDR, cfg.cluster_advertise.to_string()),
            (key::CAPABILITIES, capability_gossip_value(cfg.capabilities)),
            (key::QUEUE_DEPTH, "0".to_string()),
            (key::CONN_COUNT, "0".to_string()),
            (key::ACCEPTING, accepting.to_string()),
            (key::TASK_GATES, task_gate_gossip_value(task_gates)),
        ]
        .into_iter()
        .map(|(key, value)| (key.to_string(), value))
        .collect();
        let transport = GossipTransport {
            keys,
            counters: gossip_auth.clone(),
            retention: cfg.detector.dead_node_grace + REPLAY_RETENTION_MARGIN,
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
                gossip_auth,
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
            auth_rejects: self.gossip_auth.rejects.load(Ordering::Relaxed),
            version_mismatches: self.gossip_auth.version_mismatches.load(Ordering::Relaxed),
            gossip_accepts: self
                .gossip_auth
                .accepts
                .each_ref()
                .map(|count| count.load(Ordering::Relaxed)),
        }
    }

    #[cfg(test)]
    pub(crate) fn foreign_datagrams(&self) -> u64 {
        self.gossip_auth.foreign.load(Ordering::Relaxed)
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
    pub capabilities: ProcessCapabilities,
    pub accepting: bool,
    pub task_gates: TaskAdmissionGates,
    pub queue_depth: u32,
    pub conn_count: u64,
    /// Resident 放置候选资格位（来自 gossip kv）；缺失时默认 `false`，不因字段缺省丢弃整条 peer。
    pub resident_hosting: bool,
    /// 对端是否接纳新的 dispatch 与 Task 执行路由（drain 开始即为 `false`，不影响 Resident 放置）；缺失时默认 `true`，保证增量滚动期间未发布该键的对端仍留在执行候选集。
    pub work_intake: bool,
    /// 对端发布的放置视图指纹（`placement::projection_digest`）；缺失或格式错误时记为 `None`，不丢弃整条 peer。
    pub placement_view: Option<u64>,
    /// 对端报告为静默（`PLACEMENT_PROBE_SILENCE` 以上未收到放置探针）的成员列表（升序）；缺失或格式错误时记为空。
    pub placement_silent: Vec<NodeId>,
    /// 对端集群一致键的摘要（`cluster_consistent_digest`）；未发布或格式错误时记为 `None`，不参与比对。
    pub cluster_consistent: Option<u64>,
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
    /// 集群名相同、密钥不同而被丢弃的 gossip datagram 累计数。
    pub auth_rejects: u64,
    /// 集群名相同、`HELLO_VERSION` 不同而被丢弃的 gossip datagram 累计数。
    pub version_mismatches: u64,
    /// 本集群 gossip datagram 认证通过的累计数，按 `KeySlot` 下标。
    pub gossip_accepts: [u64; 2],
}

fn retain_peer(peer: LivePeer, peers: &mut Vec<LivePeer>) {
    if peers.len() < MAX_NODES {
        peers.push(peer);
    }
}

mod gossip_values;
#[cfg(test)]
mod tests;
mod transport;

#[cfg(any(test, feature = "fuzz"))]
pub(crate) use gossip_values::parse_capabilities;
pub(crate) use gossip_values::{
    capability_gossip_value, cluster_consistent_gossip_value, key, placement_silent_gossip_value,
    placement_view_gossip_value, task_gate_gossip_value,
};
use gossip_values::{gossip_liveness, parse_live_peer};
#[cfg(feature = "fuzz")]
pub(crate) use gossip_values::{
    gossip_liveness as fuzz_gossip_liveness, parse_live_peer as fuzz_parse_live_peer,
    parse_placement_silent, parse_placement_view, parse_task_gates,
};
#[cfg(test)]
pub(crate) use transport::write_header;
pub(crate) use transport::GossipKeys;
#[cfg(any(test, feature = "fuzz"))]
pub(crate) use transport::HEADER_LEN as GOSSIP_HEADER_LEN;
#[cfg(feature = "fuzz")]
pub(crate) use transport::{
    open as open_gossip, Dropped, GossipSealer, ReplayWindow, OVERHEAD as GOSSIP_OVERHEAD,
    WINDOW as REPLAY_WINDOW,
};
use transport::{GossipAuthCounters, GossipTransport};
