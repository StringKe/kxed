//! 监听地址的缺省推导：cluster bind 按是否组网取缺省，gossip 与 cluster 同 IP、端口加 1，部署只需写一个 bind。

use super::discovery::{CidrSelector, resolve_cidr_advertise};
use super::{FabricConfigError, is_unspecified, parse_addr, socket_addr};
use std::net::SocketAddr;

/// cluster 与 gossip 各有一组 bind/advertise 键，报错按端点写出键名与对应环境变量，运维照着设就能生效。
#[derive(Clone, Copy, Debug)]
pub(super) enum Endpoint {
    Cluster,
    Gossip,
}

impl Endpoint {
    fn key(self) -> &'static str {
        match self {
            Self::Cluster => "cluster",
            Self::Gossip => "gossip",
        }
    }

    fn remedy(self) -> String {
        let key = self.key();
        let env = key.to_ascii_uppercase();
        format!(
            "set fabric.{key}.advertise (KXED__FABRIC__{env}__ADVERTISE), fabric.pod_ip (KXED__FABRIC__POD_IP), or fabric.advertise_cidr (KXED__FABRIC__ADVERTISE_CIDR) to the unicast address peers dial"
        )
    }
}

/// 显式 advertise 优先；非通配 bind 直接对外通告；通配 bind 按 pod_ip 或 advertise_cidr 补出单播 IP。
pub(super) fn resolve_advertise(
    endpoint: Endpoint,
    explicit: Option<&str>,
    bind: SocketAddr,
    pod_ip: Option<&str>,
    advertise_cidr: Option<CidrSelector>,
) -> Result<SocketAddr, FabricConfigError> {
    if let Some(explicit) = explicit {
        return parse_addr(explicit);
    }
    if !is_unspecified(bind.ip()) {
        return Ok(bind);
    }
    if let Some(ip) = pod_ip.filter(|ip| !ip.is_empty()) {
        return socket_addr(ip, bind.port());
    }
    if let Some(selector) = advertise_cidr {
        return resolve_cidr_advertise(selector, bind);
    }
    let (key, remedy) = (endpoint.key(), endpoint.remedy());
    Err(FabricConfigError::Invalid(format!(
        "fabric.{key}.bind is a wildcard address; {remedy}"
    )))
}

/// 对端拿 advertise 回拨，未指定地址与组播地址都拨不通。
pub(super) fn check_advertise(
    endpoint: Endpoint,
    address: SocketAddr,
) -> Result<(), FabricConfigError> {
    if is_unspecified(address.ip()) || address.ip().is_multicast() {
        let (key, remedy) = (endpoint.key(), endpoint.remedy());
        return Err(FabricConfigError::Invalid(format!(
            "fabric.{key}.advertise must not be an unspecified or multicast address; {remedy}"
        )));
    }
    Ok(())
}

/// 组网进程的固定缺省端口，其他进程按文档里的 `:7901` 把它当 seed。
const CLUSTERED_CLUSTER_BIND: &str = "127.0.0.1:7900";
/// 没有 seeds 的单进程不需要固定端口，取内核分配端口让同机多个应用互不冲突。
const STANDALONE_CLUSTER_BIND: &str = "127.0.0.1:0";

pub(super) fn cluster_bind(
    explicit: Option<&str>,
    seeds: &[String],
) -> Result<SocketAddr, FabricConfigError> {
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
) -> Result<SocketAddr, FabricConfigError> {
    if let Some(explicit) = explicit.map(str::trim).filter(|value| !value.is_empty()) {
        return parse_addr(explicit);
    }
    let port = match cluster_bind.port() {
        0 => 0,
        port => port.checked_add(1).ok_or_else(|| {
            FabricConfigError::Invalid(
                "fabric.gossip.bind is required when fabric.cluster.bind uses port 65535".into(),
            )
        })?,
    };
    Ok(SocketAddr::new(cluster_bind.ip(), port))
}
