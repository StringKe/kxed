//! gossip 监听地址的缺省推导：与 cluster 同 IP、端口加 1，部署只需写一个 bind。

use super::{parse_addr, ConfigError};
use std::net::SocketAddr;

/// cluster 端口为 0 时 gossip 同样取内核分配的端口；65535 之后没有端口可推，必须显式给出。
pub(super) fn gossip_bind(
    cluster_bind: SocketAddr,
    explicit: Option<&str>,
) -> Result<SocketAddr, ConfigError> {
    if let Some(explicit) = explicit.map(str::trim).filter(|value| !value.is_empty()) {
        return parse_addr(explicit);
    }
    let port = match cluster_bind.port() {
        0 => 0,
        port => port.checked_add(1).ok_or_else(|| {
            ConfigError::Invalid(
                "fabric.gossip.bind is required when fabric.cluster.bind uses port 65535".into(),
            )
        })?,
    };
    Ok(SocketAddr::new(cluster_bind.ip(), port))
}
