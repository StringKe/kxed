//! 第 1 层：对端地址发现抽象（`PeerDiscovery`）及其内置实现（静态/DNS seeds、UDP 组播、共享存储心跳）。

use crate::fabric::handle::FabricHandle;
use crate::fabric::types::NodeId;
use async_trait::async_trait;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{mpsc, Notify};

pub mod multicast;
pub mod seed;
pub mod storage;
#[cfg(test)]
mod tests;

pub use multicast::MulticastDiscovery;
pub use seed::{system_seed_lookup, SeedDiscovery};
pub use storage::{StorageDiscovery, StorageDiscoveryClient};

/// 第 1 层：对端地址发现抽象。
///
/// 负责产出或周期刷新候选对端的成员面地址（`SocketAddr`），再由第 2 层 [`crate::fabric::MembershipBackend::hint_peer`] 消费。
#[async_trait]
pub trait PeerDiscovery: Send + Sync + 'static {
    /// 发现器名称，用于日志与后台服务任务标识。
    fn name(&self) -> &'static str;

    /// 单次拉取或刷新当前候选对端地址列表。
    async fn discover(&self, ctx: &DiscoveryCtx) -> anyhow::Result<Vec<SocketAddr>>;

    /// 建议的轮询刷新间隔；返回 `None` 表示由自定义 `run` 循环控制，不启用默认周期轮询。
    fn refresh_interval(&self, ctx: &DiscoveryCtx) -> Option<Duration> {
        Some(ctx.default_refresh_interval())
    }

    /// 长期运行的发现循环。默认按 `refresh_interval` 周期调用 [`PeerDiscovery::discover`] 并通过 [`PeerSink::report`] 上报候选地址，
    /// 直到 [`DiscoveryCtx::cancelled`] 触发；推送型发现器（例如 UDP 组播）可覆写此方法。
    async fn run(&self, ctx: DiscoveryCtx, sink: PeerSink) {
        let Some(period) = self.refresh_interval(&ctx) else {
            ctx.cancelled().await;
            return;
        };
        let mut interval = tokio::time::interval(period.max(Duration::from_millis(1)));
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                _ = interval.tick() => {}
                () = ctx.cancelled() => return,
            }
            match self.discover(&ctx).await {
                Ok(addrs) if !addrs.is_empty() => sink.report(addrs).await,
                Ok(_) => {}
                Err(error) => {
                    tracing::debug!(
                        discovery = self.name(),
                        error = %error,
                        "fabric peer discovery tick failed"
                    );
                }
            }
        }
    }
}

/// 发现器运行期只读上下文，提供本机身份、集群状态与停机取消信号。
#[derive(Clone)]
pub struct DiscoveryCtx {
    inner: DiscoveryCtxInner,
}

#[derive(Clone)]
enum DiscoveryCtxInner {
    Fabric {
        handle: FabricHandle,
        default_refresh_interval: Duration,
    },
    Standalone(Arc<StandaloneDiscoveryState>),
}

struct StandaloneDiscoveryState {
    local_id: NodeId,
    cluster_id: String,
    local_gossip_addr: Option<SocketAddr>,
    placement_quorum: usize,
    default_refresh_interval: Duration,
    cancelled: AtomicBool,
    cancel_notify: Notify,
}

impl DiscoveryCtx {
    pub(crate) fn for_fabric(handle: FabricHandle, default_refresh_interval: Duration) -> Self {
        Self {
            inner: DiscoveryCtxInner::Fabric {
                handle,
                default_refresh_interval,
            },
        }
    }

    /// 构造不依赖完整 `FabricHandle` 的独立上下文，便于单元测试或宿主独立驱动发现器。
    pub fn standalone(
        local_id: NodeId,
        cluster_id: impl Into<String>,
        local_gossip_addr: Option<SocketAddr>,
        default_refresh_interval: Duration,
    ) -> (Self, DiscoveryCancel) {
        let state = Arc::new(StandaloneDiscoveryState {
            local_id,
            cluster_id: cluster_id.into(),
            local_gossip_addr,
            placement_quorum: 2,
            default_refresh_interval,
            cancelled: AtomicBool::new(false),
            cancel_notify: Notify::new(),
        });
        (
            Self {
                inner: DiscoveryCtxInner::Standalone(state.clone()),
            },
            DiscoveryCancel { state },
        )
    }

    pub fn local_id(&self) -> NodeId {
        match &self.inner {
            DiscoveryCtxInner::Fabric { handle, .. } => handle.local_id(),
            DiscoveryCtxInner::Standalone(state) => state.local_id,
        }
    }

    pub fn cluster_id(&self) -> &str {
        match &self.inner {
            DiscoveryCtxInner::Fabric { handle, .. } => handle.cluster_id(),
            DiscoveryCtxInner::Standalone(state) => &state.cluster_id,
        }
    }

    pub fn local_gossip_addr(&self) -> Option<SocketAddr> {
        match &self.inner {
            DiscoveryCtxInner::Fabric { handle, .. } => handle.gossip_advertise(),
            DiscoveryCtxInner::Standalone(state) => state.local_gossip_addr,
        }
    }

    pub fn placement_quorum(&self) -> usize {
        match &self.inner {
            DiscoveryCtxInner::Fabric { handle, .. } => handle.placement_quorum(),
            DiscoveryCtxInner::Standalone(state) => state.placement_quorum,
        }
    }

    pub fn live_peer_count(&self) -> usize {
        match &self.inner {
            DiscoveryCtxInner::Fabric { handle, .. } => handle.live_peer_count(),
            DiscoveryCtxInner::Standalone(_) => 0,
        }
    }

    pub fn has_live_peers(&self) -> bool {
        self.live_peer_count() > 0
    }

    pub fn is_known_gossip_addr(&self, addr: SocketAddr) -> bool {
        match &self.inner {
            DiscoveryCtxInner::Fabric { handle, .. } => handle.is_known_gossip_addr(addr),
            DiscoveryCtxInner::Standalone(_) => false,
        }
    }

    pub fn default_refresh_interval(&self) -> Duration {
        match &self.inner {
            DiscoveryCtxInner::Fabric {
                default_refresh_interval,
                ..
            } => *default_refresh_interval,
            DiscoveryCtxInner::Standalone(state) => state.default_refresh_interval,
        }
    }

    pub fn is_cancelled(&self) -> bool {
        match &self.inner {
            DiscoveryCtxInner::Fabric { handle, .. } => !handle.is_running(),
            DiscoveryCtxInner::Standalone(state) => state.cancelled.load(Ordering::Acquire),
        }
    }

    pub async fn cancelled(&self) {
        match &self.inner {
            DiscoveryCtxInner::Fabric { handle, .. } => handle.wait_closed().await,
            DiscoveryCtxInner::Standalone(state) => {
                let notified = state.cancel_notify.notified();
                if state.cancelled.load(Ordering::Acquire) {
                    return;
                }
                notified.await;
            }
        }
    }

    pub(crate) fn record_seed_resolve_failure(&self) {
        if let DiscoveryCtxInner::Fabric { handle, .. } = &self.inner {
            handle
                .metrics()
                .seed_resolve_failures
                .fetch_add(1, Ordering::Relaxed);
        }
    }

    #[cfg(test)]
    pub(crate) fn record_seed_refresh_tick(&self) {
        if let DiscoveryCtxInner::Fabric { handle, .. } = &self.inner {
            handle.record_seed_refresh_tick();
        }
    }
}

/// 配合 [`DiscoveryCtx::standalone`] 使用的取消句柄。
#[derive(Clone)]
pub struct DiscoveryCancel {
    state: Arc<StandaloneDiscoveryState>,
}

impl DiscoveryCancel {
    pub fn cancel(&self) {
        self.state.cancelled.store(true, Ordering::Release);
        self.state.cancel_notify.notify_waiters();
    }
}

/// 发现器向成员面上报候选对端地址的输出通道。
#[derive(Clone)]
pub struct PeerSink {
    inner: PeerSinkInner,
}

#[derive(Clone)]
enum PeerSinkInner {
    Fabric(FabricHandle),
    Channel(mpsc::UnboundedSender<SocketAddr>),
}

impl PeerSink {
    pub(crate) fn for_fabric(handle: FabricHandle) -> Self {
        Self {
            inner: PeerSinkInner::Fabric(handle),
        }
    }

    /// 构造基于通道的收集型 `PeerSink`，便于单元测试与外部消费。
    pub fn channel() -> (Self, mpsc::UnboundedReceiver<SocketAddr>) {
        let (tx, rx) = mpsc::unbounded_channel();
        (
            Self {
                inner: PeerSinkInner::Channel(tx),
            },
            rx,
        )
    }

    pub async fn report(&self, addrs: impl IntoIterator<Item = SocketAddr>) {
        match &self.inner {
            PeerSinkInner::Fabric(handle) => handle.discover_peers(addrs).await,
            PeerSinkInner::Channel(tx) => {
                for addr in addrs {
                    let _ = tx.send(addr);
                }
            }
        }
    }
}

/// 最简静态候选地址发现器：按周期上报固定 `SocketAddr` 列表。
pub struct StaticPeerDiscovery {
    peers: Vec<SocketAddr>,
    refresh_interval: Option<Duration>,
}

impl StaticPeerDiscovery {
    pub fn new(peers: impl IntoIterator<Item = SocketAddr>) -> Self {
        Self {
            peers: peers.into_iter().collect(),
            refresh_interval: None,
        }
    }

    pub fn with_refresh_interval(mut self, interval: Duration) -> Self {
        self.refresh_interval = Some(interval);
        self
    }
}

#[async_trait]
impl PeerDiscovery for StaticPeerDiscovery {
    fn name(&self) -> &'static str {
        "static-peers"
    }

    async fn discover(&self, _ctx: &DiscoveryCtx) -> anyhow::Result<Vec<SocketAddr>> {
        Ok(self.peers.clone())
    }

    fn refresh_interval(&self, ctx: &DiscoveryCtx) -> Option<Duration> {
        Some(
            self.refresh_interval
                .unwrap_or_else(|| ctx.default_refresh_interval()),
        )
    }
}
