use crate::consensus::error::ConsensusError;
use crate::consensus::transport::{
    ConsensusRpc, ConsensusRpcResponse, ConsensusTransport, RpcHandler,
};
use crate::consensus::types::NodeId;
use async_trait::async_trait;
use parking_lot::RwLock;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio_util::sync::CancellationToken;

#[derive(Default)]
struct NetworkState {
    handlers: HashMap<NodeId, Arc<dyn RpcHandler>>,
    /// 被阻断的有向边 `(from, to)`。
    blocked_links: HashSet<(NodeId, NodeId)>,
    /// 模拟宕机/完全断网的节点集合。
    disconnected: HashSet<NodeId>,
    /// 有向边丢包概率 `[0.0, 1.0]`。
    drop_rates: HashMap<(NodeId, NodeId), f64>,
    /// 有向边固定延迟。
    latencies: HashMap<(NodeId, NodeId), Duration>,
}

/// 可注入网络分区、节点宕机、丢包与延迟的确定性内存模拟网络。
pub struct FaultNetwork {
    state: RwLock<NetworkState>,
    rng_state: AtomicU64,
}

impl Default for FaultNetwork {
    fn default() -> Self {
        Self {
            state: RwLock::new(NetworkState::default()),
            rng_state: AtomicU64::new(0x9E37_79B9_7F4A_7C15),
        }
    }
}

impl FaultNetwork {
    pub fn new(seed: u64) -> Arc<Self> {
        let initial = if seed == 0 {
            0x9E37_79B9_7F4A_7C15
        } else {
            seed
        };
        Arc::new(Self {
            state: RwLock::new(NetworkState::default()),
            rng_state: AtomicU64::new(initial),
        })
    }

    /// 为指定节点创建一个绑定到本网络的 `InMemoryTransport`。
    pub fn transport(self: &Arc<Self>, local_id: NodeId) -> Arc<InMemoryTransport> {
        Arc::new(InMemoryTransport {
            local_id,
            network: Arc::clone(self),
        })
    }

    /// 在两组节点之间注入双向网络分区。
    pub fn partition(&self, group_a: &[NodeId], group_b: &[NodeId]) {
        let mut guard = self.state.write();
        for &a in group_a {
            for &b in group_b {
                guard.blocked_links.insert((a, b));
                guard.blocked_links.insert((b, a));
            }
        }
    }

    /// 将单个节点与其余所有节点双向隔离。
    pub fn isolate(&self, node: NodeId, all_nodes: &[NodeId]) {
        let others: Vec<NodeId> = all_nodes.iter().copied().filter(|&n| n != node).collect();
        self.partition(&[node], &others);
    }

    /// 恢复单个节点的全部连接。
    pub fn heal_node(&self, node: NodeId) {
        let mut guard = self.state.write();
        guard
            .blocked_links
            .retain(|&(from, to)| from != node && to != node);
        guard.disconnected.remove(&node);
    }

    /// 清除所有分区、断网、丢包与延迟注入。
    pub fn heal_all(&self) {
        let mut guard = self.state.write();
        guard.blocked_links.clear();
        guard.disconnected.clear();
        guard.drop_rates.clear();
        guard.latencies.clear();
    }

    /// 标记节点离线（模拟宕机）。
    pub fn disconnect(&self, node: NodeId) {
        self.state.write().disconnected.insert(node);
    }

    /// 恢复节点在线。
    pub fn reconnect(&self, node: NodeId) {
        self.state.write().disconnected.remove(&node);
    }

    /// 设置有向链路 `(from -> to)` 的丢包率 `[0.0, 1.0]`。
    pub fn set_drop_rate(&self, from: NodeId, to: NodeId, rate: f64) {
        let clamped = rate.clamp(0.0, 1.0);
        let mut guard = self.state.write();
        if clamped == 0.0 {
            guard.drop_rates.remove(&(from, to));
        } else {
            guard.drop_rates.insert((from, to), clamped);
        }
    }

    /// 设置有向链路 `(from -> to)` 的固定网络延迟。
    pub fn set_latency(&self, from: NodeId, to: NodeId, delay: Duration) {
        let mut guard = self.state.write();
        if delay.is_zero() {
            guard.latencies.remove(&(from, to));
        } else {
            guard.latencies.insert((from, to), delay);
        }
    }

    fn next_unit_f64(&self) -> f64 {
        let mut x = self.rng_state.load(Ordering::Relaxed);
        loop {
            let mut next = x;
            next ^= next >> 12;
            next ^= next << 25;
            next ^= next >> 27;
            match self.rng_state.compare_exchange_weak(
                x,
                next,
                Ordering::Relaxed,
                Ordering::Relaxed,
            ) {
                Ok(_) => {
                    let val = next.wrapping_mul(0x2545_F491_4F6C_DD1D);
                    return (val >> 11) as f64 / ((1u64 << 53) as f64);
                }
                Err(cur) => x = cur,
            }
        }
    }
}

/// 进程内零套接字传输实现，配合 [`FaultNetwork`] 支持确定性网络故障注入测试。
pub struct InMemoryTransport {
    local_id: NodeId,
    network: Arc<FaultNetwork>,
}

impl InMemoryTransport {
    pub fn local_id(&self) -> NodeId {
        self.local_id
    }
}

#[async_trait]
impl ConsensusTransport for InMemoryTransport {
    async fn send_rpc(
        &self,
        target: NodeId,
        request: ConsensusRpc,
    ) -> Result<ConsensusRpcResponse, ConsensusError> {
        let (handler, delay, drop_rate, blocked) = {
            let guard = self.network.state.read();
            let blocked = guard.disconnected.contains(&self.local_id)
                || guard.disconnected.contains(&target)
                || guard.blocked_links.contains(&(self.local_id, target));
            let drop_rate = guard
                .drop_rates
                .get(&(self.local_id, target))
                .copied()
                .unwrap_or(0.0);
            let delay = guard
                .latencies
                .get(&(self.local_id, target))
                .copied()
                .unwrap_or(Duration::ZERO);
            let handler = guard.handlers.get(&target).cloned();
            (handler, delay, drop_rate, blocked)
        };

        if blocked {
            return Err(ConsensusError::transport(format!(
                "link {} -> {} is partitioned or disconnected",
                self.local_id, target
            )));
        }

        if drop_rate > 0.0 && self.network.next_unit_f64() < drop_rate {
            return Err(ConsensusError::transport(format!(
                "packet {} -> {} dropped by fault injection",
                self.local_id, target
            )));
        }

        if !delay.is_zero() {
            tokio::time::sleep(delay).await;
        }

        let Some(handler) = handler else {
            return Err(ConsensusError::transport(format!(
                "target node {target} is not serving"
            )));
        };

        let response = handler.handle_rpc(self.local_id, request).await;

        // 返回路径同样受分区与断网影响。
        let return_blocked = {
            let guard = self.network.state.read();
            guard.disconnected.contains(&self.local_id)
                || guard.disconnected.contains(&target)
                || guard.blocked_links.contains(&(target, self.local_id))
        };
        if return_blocked {
            return Err(ConsensusError::transport(format!(
                "return link {} -> {} is partitioned or disconnected",
                target, self.local_id
            )));
        }

        Ok(response)
    }

    async fn serve(
        &self,
        handler: Arc<dyn RpcHandler>,
        stop: CancellationToken,
    ) -> Result<(), ConsensusError> {
        self.network
            .state
            .write()
            .handlers
            .insert(self.local_id, handler);
        stop.cancelled().await;
        self.network.state.write().handlers.remove(&self.local_id);
        Ok(())
    }
}
