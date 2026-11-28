use super::FabricHandle;
use crate::config::{FabricDiscoveryMode, FabricMembershipBackend};
use std::net::SocketAddr;
use std::sync::atomic::Ordering;

impl FabricHandle {
    pub fn cluster_id(&self) -> &str {
        &self.inner.cluster_id
    }

    pub fn discovery_mode(&self) -> FabricDiscoveryMode {
        self.inner.discovery_mode
    }

    pub fn membership_backend(&self) -> FabricMembershipBackend {
        self.inner.membership_backend
    }

    /// 向未知对端的成员面端点发起一次探测或握手提示，供第 1 层 `PeerDiscovery` 与宿主共享存储发现注入对端地址。
    pub async fn discover_peers(&self, addresses: impl IntoIterator<Item = SocketAddr>) {
        let Some(membership) = self.inner.membership.lock().clone() else {
            return;
        };
        let local = *self.inner.gossip_addr.lock();
        let members = self.inner.members.load_full();
        for address in addresses {
            if Some(address) == local
                || address.ip().is_unspecified()
                || address.ip().is_multicast()
                || address.port() == 0
                || members.values().any(|peer| peer.gossip_addr == address)
            {
                continue;
            }
            if let Err(error) = membership.hint_peer(address).await {
                tracing::debug!(%address, error = %error, "fabric peer discovery hint skipped");
                return;
            }
        }
    }

    pub(crate) fn live_peer_count(&self) -> usize {
        self.inner.members.load().len()
    }

    pub(crate) fn is_known_gossip_addr(&self, address: SocketAddr) -> bool {
        self.inner
            .members
            .load()
            .values()
            .any(|peer| peer.gossip_addr == address)
    }

    pub(crate) async fn wait_closed(&self) {
        let notified = self.inner.close_notify.notified();
        if self.inner.closed.load(Ordering::Acquire) {
            return;
        }
        notified.await;
    }

    #[cfg(test)]
    pub(crate) fn record_seed_refresh_tick(&self) {
        self.inner
            .seed_refresh_ticks
            .fetch_add(1, Ordering::SeqCst);
    }
}
