//! 共享存储心跳发现器（第 1 层 `PeerDiscovery` 实现）：通过外部 SQL / Redis 等共享控制表登记本机地址并拉取存活对端地址。

use super::{DiscoveryCtx, PeerDiscovery, PeerSink};
use async_trait::async_trait;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

const DEFAULT_PEER_SEED_TTL: Duration = Duration::from_secs(30);
const DEFAULT_BOOTSTRAP_INTERVAL: Duration = Duration::from_millis(500);
const DEFAULT_STEADY_INTERVAL: Duration = Duration::from_secs(5);

/// 共享存储对端地址表的读写接口，由宿主（例如 SQL / Redis TaskStore）实现并注入 [`StorageDiscovery`]。
#[async_trait]
pub trait StorageDiscoveryClient: Send + Sync + 'static {
    /// 写入或续租本机节点心跳，并返回同一集群中其他存活节点的成员面地址列表。
    async fn sync_peer_seed(
        &self,
        cluster_id: &str,
        node_hex: &str,
        gossip_addr: SocketAddr,
        ttl: Duration,
    ) -> anyhow::Result<Vec<SocketAddr>>;

    /// 进程退出时从共享表中移除本机心跳记录。
    async fn remove_peer_seed(&self, cluster_id: &str, node_hex: &str);
}

/// 基于共享存储心跳表的第 1 层发现器。
pub struct StorageDiscovery<C: StorageDiscoveryClient> {
    client: Arc<C>,
    ttl: Duration,
    bootstrap_interval: Duration,
    steady_interval: Duration,
}

impl<C: StorageDiscoveryClient> StorageDiscovery<C> {
    pub fn new(client: Arc<C>) -> Self {
        Self {
            client,
            ttl: DEFAULT_PEER_SEED_TTL,
            bootstrap_interval: DEFAULT_BOOTSTRAP_INTERVAL,
            steady_interval: DEFAULT_STEADY_INTERVAL,
        }
    }

    pub fn with_ttl(mut self, ttl: Duration) -> Self {
        self.ttl = ttl;
        self
    }

    pub fn with_intervals(mut self, bootstrap: Duration, steady: Duration) -> Self {
        self.bootstrap_interval = bootstrap;
        self.steady_interval = steady;
        self
    }
}

#[async_trait]
impl<C: StorageDiscoveryClient> PeerDiscovery for StorageDiscovery<C> {
    fn name(&self) -> &'static str {
        "storage-discovery"
    }

    async fn discover(&self, ctx: &DiscoveryCtx) -> anyhow::Result<Vec<SocketAddr>> {
        let Some(gossip_addr) = ctx.local_gossip_addr() else {
            return Ok(Vec::new());
        };
        let node_hex = ctx.local_id().hex();
        self.client
            .sync_peer_seed(ctx.cluster_id(), &node_hex, gossip_addr, self.ttl)
            .await
    }

    fn refresh_interval(&self, _ctx: &DiscoveryCtx) -> Option<Duration> {
        Some(self.bootstrap_interval)
    }

    async fn run(&self, ctx: DiscoveryCtx, sink: PeerSink) {
        let Some(gossip_addr) = ctx.local_gossip_addr() else {
            ctx.cancelled().await;
            return;
        };
        let cluster_id = ctx.cluster_id().to_owned();
        let node_hex = ctx.local_id().hex();
        let mut interval = tokio::time::interval(self.bootstrap_interval);
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut last_sync = None::<tokio::time::Instant>;
        loop {
            tokio::select! {
                biased;
                () = ctx.cancelled() => {
                    self.client.remove_peer_seed(&cluster_id, &node_hex).await;
                    return;
                }
                _ = interval.tick() => {}
            }
            let wait = if ctx.has_live_peers() {
                self.steady_interval
            } else {
                self.bootstrap_interval
            };
            if last_sync.is_some_and(|at| at.elapsed() < wait) {
                continue;
            }
            last_sync = Some(tokio::time::Instant::now());
            match self
                .client
                .sync_peer_seed(&cluster_id, &node_hex, gossip_addr, self.ttl)
                .await
            {
                Ok(peers) if !peers.is_empty() => sink.report(peers).await,
                Ok(_) => {}
                Err(error) => {
                    tracing::debug!(error = %error, "fabric storage peer discovery tick failed");
                }
            }
        }
    }
}
