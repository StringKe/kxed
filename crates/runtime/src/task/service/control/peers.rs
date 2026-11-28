//! 共享控制表承载的跨节点 gossip 种子心跳，供 `fabric.discovery.mode = "storage"` 交换存活节点地址。

use super::super::TaskService;
use crate::task::storage::{ControlKind, ControlRow};
use std::net::SocketAddr;
use std::time::Duration;

fn peer_prefix(cluster_id: &str) -> String {
    let hash = blake3::hash(cluster_id.as_bytes());
    format!("peer:{}:", &hash.to_hex()[..16])
}

fn peer_row_name(cluster_id: &str, node_hex: &str) -> String {
    format!("{}{node_hex}", peer_prefix(cluster_id))
}

impl TaskService {
    /// 控制行是否落在跨进程可读的共享存储（持久 Task 存储或业务库的 `kxed_task_control` 表）上。
    #[doc(hidden)]
    pub fn has_shared_control(&self) -> bool {
        self.inner.durable.get().is_some() || self.inner.queue_control.shared.get().is_some()
    }

    /// 续期本节点的 `gossip_advertise` 心跳行，并返回同 `cluster_id` 下其他未过期节点的地址。
    #[doc(hidden)]
    pub async fn sync_peer_seed(
        &self,
        cluster_id: &str,
        node_hex: &str,
        gossip_addr: SocketAddr,
        ttl: Duration,
    ) -> Result<Vec<SocketAddr>, String> {
        let own_name = peer_row_name(cluster_id, node_hex);
        let row = ControlRow::new(ControlKind::PeerSeed, own_name.clone())
            .with_payload(gossip_addr.to_string());
        self.put_control_raw(row, Some(ttl))
            .await
            .map_err(|fault| format!("{fault:?}"))?;
        let rows = self
            .control_rows()
            .await
            .map_err(|fault| format!("{fault:?}"))?;
        let prefix = peer_prefix(cluster_id);
        let peers = rows
            .into_iter()
            .filter(|entry| {
                entry.kind == ControlKind::PeerSeed
                    && entry.name.starts_with(&prefix)
                    && entry.name != own_name
            })
            .filter_map(|entry| entry.payload.parse::<SocketAddr>().ok())
            .collect();
        Ok(peers)
    }

    /// 停机时主动删除本节点种子行，避免新启动节点向已下线端口发探测报文。
    #[doc(hidden)]
    pub async fn remove_peer_seed(&self, cluster_id: &str, node_hex: &str) {
        let own_name = peer_row_name(cluster_id, node_hex);
        let _ = self
            .delete_control_raw(ControlKind::PeerSeed, &own_name)
            .await;
    }
}
