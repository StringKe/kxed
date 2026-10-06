//! 监听地址的缺省推导：cluster bind 按是否组网取缺省，gossip 与 cluster 同 IP、端口加 1，部署只需写一个 bind。

use super::{parse_addr, ConfigError};
use std::net::SocketAddr;

/// 组网进程的固定缺省端口，其他进程按文档里的 `:7901` 把它当 seed。
const CLUSTERED_CLUSTER_BIND: &str = "127.0.0.1:7900";
/// 没有 seeds 的单进程不需要固定端口，取内核分配端口让同机多个应用互不冲突。
const STANDALONE_CLUSTER_BIND: &str = "127.0.0.1:0";

pub(super) fn cluster_bind(
    explicit: Option<&str>,
    seeds: &[String],
) -> Result<SocketAddr, ConfigError> {
    match explicit.map(str::trim).filter(|value| !value.is_empty()) {
        Some(explicit) => parse_addr(explicit),
        None if seeds.is_empty() => parse_addr(STANDALONE_CLUSTER_BIND),
        None => parse_addr(CLUSTERED_CLUSTER_BIND),
    }
}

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
