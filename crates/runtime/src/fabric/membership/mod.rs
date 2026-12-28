//! 第 2 层：成员面抽象（`MembershipBackend`）及其内置实现（`ChitchatMembership`、`StaticMembership`）。

use crate::fabric::TaskAdmissionGates;
use crate::fabric::placement::MemberFacts;
use crate::fabric::types::{MAX_NODES, NodeId, ProcessCapabilities};
use async_trait::async_trait;
use std::future::Future;
use std::net::SocketAddr;
use std::pin::Pin;
use std::time::Duration;

mod chitchat_backend;
mod gossip_values;
mod static_backend;
#[cfg(test)]
mod tests;
mod transport;

pub use chitchat_backend::ChitchatMembership;
#[cfg(test)]
pub(crate) use chitchat_backend::ChitchatMembership as Membership;
pub use static_backend::{StaticMembership, StaticPeer};

/// 重放窗口表项在 `dead_node_grace` 之后再留的时间：表项逐出前 chitchat 已删掉对应成员。
pub(crate) const REPLAY_RETENTION_MARGIN: Duration = Duration::from_secs(600);

pub type MembershipTermination = Pin<Box<dyn Future<Output = anyhow::Result<()>> + Send + 'static>>;

/// 第 2 层：集群成员视图与键值元数据同步后端抽象。
///
/// 负责维护集群内活跃成员视图、同步本机键值状态（如 `accepting`、`queue_depth`、`placement_view`）并接收来自第 1 层发现器的候选对端提示。
#[async_trait]
pub trait MembershipBackend: Send + Sync + 'static {
    /// 后端名称（例如 `"chitchat"`、`"static"`）。
    fn name(&self) -> &'static str;

    /// 本机逻辑节点 ID。
    fn local_id(&self) -> NodeId;

    /// 返回当前存活对端快照（不含本机，受 `MAX_NODES` 上界约束）。
    fn live_peers(&self) -> LivePeerSnapshot;

    /// 该后端是否适合高频瞬时 KV 写入（如 `queue_depth`、`conn_count`）。
    ///
    /// Gossip 最终一致后端返回 `true`；静态列表或强一致后端（如 Raft/etcd）应返回 `false`，避免每 tick 的负载上报造成 WAL 写放大。
    fn supports_ephemeral_kv(&self) -> bool {
        true
    }

    /// 发布或更新本机键值状态。
    async fn set_kv(&self, key: &str, value: &str);

    /// 向发现层上报的候选对端地址发起一次成员面探测或握手提示（例如 gossip Syn）。
    async fn hint_peer(&self, addr: SocketAddr) -> anyhow::Result<()>;

    /// 在指定截止时间前优雅关闭后端；返回 `(结果, 是否在期限内优雅结束)`。
    async fn shutdown_by(&self, deadline: std::time::Instant) -> (anyhow::Result<()>, bool);

    /// 优雅关闭后端；默认实现以 30 秒为期限调用 `shutdown_by`。
    async fn shutdown(&self) -> anyhow::Result<()> {
        let (result, _) = self
            .shutdown_by(std::time::Instant::now() + Duration::from_secs(30))
            .await;
        result
    }

    /// 立即中止后端，不等待优雅退出。
    fn abort(&self);

    #[cfg(test)]
    fn foreign_datagrams(&self) -> u64 {
        0
    }
}

/// Gossip / Chitchat 后端专属的认证与版本校验累计计数。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GossipMetricsSnapshot {
    /// 集群名相同、密钥不同而被丢弃的 gossip datagram 累计数。
    pub auth_rejects: u64,
    /// 集群名相同、`HELLO_VERSION` 不同而被丢弃的 gossip datagram 累计数。
    pub version_mismatches: u64,
    /// 本集群 gossip datagram 认证通过的累计数，按 `KeySlot` 下标。
    pub gossip_accepts: [u64; 2],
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

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LivePeerSnapshot {
    pub peers: Vec<LivePeer>,
    pub observed_nodes: usize,
    /// Chitchat/Gossip 后端专属认证与版本指标；非 gossip 后端为 `None`。
    pub gossip_stats: Option<GossipMetricsSnapshot>,
}

pub(super) fn retain_peer(peer: LivePeer, peers: &mut Vec<LivePeer>) {
    if peers.len() < MAX_NODES {
        peers.push(peer);
    }
}

#[cfg(any(test, feature = "fuzz"))]
pub(crate) use gossip_values::{capability_gossip_value, parse_capabilities};
pub(crate) use gossip_values::{
    cluster_consistent_gossip_value, key, placement_silent_gossip_value,
    placement_view_gossip_value, task_gate_gossip_value,
};
#[cfg(test)]
use gossip_values::{gossip_liveness, parse_live_peer};
#[cfg(feature = "fuzz")]
pub(crate) use gossip_values::{
    gossip_liveness as fuzz_gossip_liveness, parse_live_peer as fuzz_parse_live_peer,
    parse_placement_silent, parse_placement_view, parse_task_gates,
};
#[cfg(any(test, feature = "fuzz"))]
pub(crate) use transport::GossipKeys;
#[cfg(any(test, feature = "fuzz"))]
pub(crate) use transport::HEADER_LEN as GOSSIP_HEADER_LEN;
#[cfg(test)]
pub(crate) use transport::write_header;
#[cfg(feature = "fuzz")]
pub(crate) use transport::{
    Dropped, GossipSealer, OVERHEAD as GOSSIP_OVERHEAD, ReplayWindow, WINDOW as REPLAY_WINDOW,
    open as open_gossip,
};
