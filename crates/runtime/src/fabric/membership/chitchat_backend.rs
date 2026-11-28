use super::gossip_values::{
    capability_gossip_value, gossip_liveness, key, parse_live_peer, task_gate_gossip_value,
};
use super::transport::{GossipAuthCounters, GossipKeys, GossipTransport};
use super::{
    retain_peer, GossipMetricsSnapshot, LivePeer, LivePeerSnapshot, MembershipBackend,
    MembershipTermination, REPLAY_RETENTION_MARGIN,
};
use crate::fabric::auth::FabricKeyring;
use crate::fabric::config::FabricSettings;
use crate::fabric::types::{NodeId, MAX_NODES};
use crate::fabric::TaskAdmissionGates;
use async_trait::async_trait;
use chitchat::{
    spawn_chitchat, Chitchat, ChitchatConfig, ChitchatHandle, ChitchatId, FailureDetectorConfig,
    NodeState, ProtocolVersion,
};
use parking_lot::Mutex;
use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use tokio::sync::{watch, Mutex as TokioMutex};

/// 基于 Chitchat 加密 UDP gossip 的内置成员面后端。
pub struct ChitchatMembership {
    handle: Mutex<Option<ChitchatHandle>>,
    pub(super) state: Arc<TokioMutex<Chitchat>>,
    live_nodes: watch::Receiver<BTreeMap<ChitchatId, NodeState>>,
    pub node_id: NodeId,
    gossip_auth: Arc<GossipAuthCounters>,
}

impl ChitchatMembership {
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

    pub fn gossip_stats(&self) -> GossipMetricsSnapshot {
        GossipMetricsSnapshot {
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
            gossip_stats: Some(self.gossip_stats()),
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

#[async_trait]
impl MembershipBackend for ChitchatMembership {
    fn name(&self) -> &'static str {
        "chitchat"
    }

    fn local_id(&self) -> NodeId {
        self.node_id
    }

    fn live_peers(&self) -> LivePeerSnapshot {
        ChitchatMembership::live_peers(self)
    }

    fn supports_ephemeral_kv(&self) -> bool {
        true
    }

    async fn set_kv(&self, key: &str, value: &str) {
        ChitchatMembership::set_kv(self, key, value).await;
    }

    async fn hint_peer(&self, addr: SocketAddr) -> anyhow::Result<()> {
        ChitchatMembership::gossip(self, addr).await
    }

    async fn shutdown_by(&self, deadline: std::time::Instant) -> (anyhow::Result<()>, bool) {
        ChitchatMembership::shutdown_by(self, deadline).await
    }

    async fn shutdown(&self) -> anyhow::Result<()> {
        ChitchatMembership::shutdown(self).await
    }

    fn abort(&self) {
        ChitchatMembership::abort(self);
    }

    #[cfg(test)]
    fn foreign_datagrams(&self) -> u64 {
        ChitchatMembership::foreign_datagrams(self)
    }
}

impl Drop for ChitchatMembership {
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
