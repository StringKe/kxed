use super::FabricHandle;
use crate::config::FabricDiscoveryMode;
use std::net::SocketAddr;

impl FabricHandle {
    pub fn cluster_id(&self) -> &str {
        &self.inner.cluster_id
    }

    pub fn discovery_mode(&self) -> FabricDiscoveryMode {
        self.inner.discovery_mode
    }

    /// 向未知对端的 gossip 端点发起一次握手交换，供组播发现与宿主共享存储发现注入对端地址。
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
            if let Err(error) = membership.gossip(address).await {
                tracing::debug!(%address, error = %error, "fabric peer discovery gossip enqueue skipped");
                return;
            }
        }
    }
}
