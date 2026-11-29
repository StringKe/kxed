//! 网卡单播地址自动推导与免手写 seeds 的节点自动发现配置。

use super::{parse_addr, FabricConfigError};
use ipnet::IpNet;
use serde::Deserialize;
use std::net::{IpAddr, SocketAddr};

pub const DEFAULT_MULTICAST_ADDR: &str = "239.255.77.88:7901";

/// 节点自动发现与组网模式：`None` 为单实例；`Seeds` 按显式 `fabric.seeds` 组网；`Multicast` 通过同集群加密组播信标互连；
/// `Storage` 由宿主在共享数据库或 Redis 控制表中登记并拉取存活节点的 gossip 地址。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FabricDiscoveryMode {
    #[default]
    None,
    Seeds,
    Multicast,
    Storage,
}

impl FabricDiscoveryMode {
    pub const fn is_enabled(self) -> bool {
        !matches!(self, Self::None)
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Seeds => "seeds",
            Self::Multicast => "multicast",
            Self::Storage => "storage",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum CidrSelector {
    Private,
    Subnet(IpNet),
}

impl CidrSelector {
    fn matches(self, ip: IpAddr) -> bool {
        match self {
            Self::Private => is_private_unicast(ip),
            Self::Subnet(net) => net.contains(&ip),
        }
    }
}

pub(super) fn parse_discovery_mode(
    value: Option<&str>,
    has_seeds: bool,
) -> Result<FabricDiscoveryMode, FabricConfigError> {
    let Some(value) = value.map(str::trim).filter(|value| !value.is_empty()) else {
        return Ok(if has_seeds {
            FabricDiscoveryMode::Seeds
        } else {
            FabricDiscoveryMode::None
        });
    };
    match value.to_ascii_lowercase().as_str() {
        "none" if has_seeds => Err(FabricConfigError::Invalid(
            "fabric.discovery.mode = \"none\" conflicts with non-empty fabric.seeds; omit fabric.seeds or set fabric.discovery.mode = \"seeds\"".into(),
        )),
        "none" => Ok(FabricDiscoveryMode::None),
        "seeds" if !has_seeds => Err(FabricConfigError::Invalid(
            "fabric.discovery.mode = \"seeds\" requires non-empty fabric.seeds".into(),
        )),
        "seeds" => Ok(FabricDiscoveryMode::Seeds),
        "multicast" => Ok(FabricDiscoveryMode::Multicast),
        "storage" => Ok(FabricDiscoveryMode::Storage),
        _ => Err(FabricConfigError::Invalid(
            "fabric.discovery.mode must be \"none\", \"seeds\", \"multicast\", or \"storage\""
                .into(),
        )),
    }
}

pub(super) fn parse_multicast_addr(value: Option<&str>) -> Result<SocketAddr, FabricConfigError> {
    let raw = value
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or(DEFAULT_MULTICAST_ADDR);
    let addr = parse_addr(raw).map_err(|_| {
        FabricConfigError::Invalid(
            "fabric.discovery.multicast_addr must be a multicast ip:nonzero-port".into(),
        )
    })?;
    check_multicast_addr(addr)?;
    Ok(addr)
}

pub(super) fn check_multicast_addr(addr: SocketAddr) -> Result<(), FabricConfigError> {
    if !addr.ip().is_multicast() || addr.port() == 0 {
        return Err(FabricConfigError::Invalid(
            "fabric.discovery.multicast_addr must be a multicast ip:nonzero-port".into(),
        ));
    }
    Ok(())
}

pub(super) fn parse_advertise_cidr(
    value: Option<&str>,
) -> Result<Option<CidrSelector>, FabricConfigError> {
    let Some(value) = value.map(str::trim).filter(|value| !value.is_empty()) else {
        return Ok(None);
    };
    if value.eq_ignore_ascii_case("private") {
        return Ok(Some(CidrSelector::Private));
    }
    let net = value.parse::<IpNet>().map_err(|_| {
        FabricConfigError::Invalid(
            "fabric.advertise_cidr must be \"private\" or an IPv4/IPv6 CIDR (for example \"10.0.0.0/8\")"
                .into(),
        )
    })?;
    Ok(Some(CidrSelector::Subnet(net)))
}

pub(super) fn resolve_cidr_advertise(
    selector: CidrSelector,
    bind: SocketAddr,
) -> Result<SocketAddr, FabricConfigError> {
    let candidates = local_interface_ips()?;
    let ip = select_interface_ip(selector, bind.is_ipv6(), &candidates)?;
    Ok(SocketAddr::new(ip, bind.port()))
}

pub(super) fn select_interface_ip(
    selector: CidrSelector,
    want_ipv6: bool,
    candidates: &[IpAddr],
) -> Result<IpAddr, FabricConfigError> {
    let mut matched: Vec<IpAddr> = candidates
        .iter()
        .copied()
        .filter(|ip| ip.is_ipv6() == want_ipv6 && is_usable_unicast(*ip) && selector.matches(*ip))
        .collect();
    matched.sort_unstable();
    matched.dedup();
    match matched.as_slice() {
        [sole] => Ok(*sole),
        [] => Err(FabricConfigError::Invalid(
            "fabric.advertise_cidr matched no active non-loopback interface address; narrow or adjust fabric.advertise_cidr, or set fabric.pod_ip".into(),
        )),
        many => {
            let list: Vec<String> = many.iter().map(ToString::to_string).collect();
            Err(FabricConfigError::Invalid(format!(
                "fabric.advertise_cidr matched multiple interface addresses ({}); narrow fabric.advertise_cidr to a single subnet or set fabric.pod_ip",
                list.join(", ")
            )))
        }
    }
}

fn is_usable_unicast(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            !v4.is_unspecified()
                && !v4.is_loopback()
                && !v4.is_link_local()
                && !v4.is_multicast()
                && !v4.is_broadcast()
        }
        IpAddr::V6(v6) => {
            !v6.is_unspecified()
                && !v6.is_loopback()
                && !v6.is_unicast_link_local()
                && !v6.is_multicast()
        }
    }
}

fn is_private_unicast(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_private(),
        IpAddr::V6(v6) => (v6.segments()[0] & 0xfe00) == 0xfc00,
    }
}

#[cfg(unix)]
fn local_interface_ips() -> Result<Vec<IpAddr>, FabricConfigError> {
    use nix::ifaddrs::getifaddrs;
    use nix::net::if_::InterfaceFlags;
    let addrs = getifaddrs().map_err(|error| {
        FabricConfigError::Io(std::io::Error::other(format!("getifaddrs: {error}")))
    })?;
    let mut ips = Vec::new();
    for entry in addrs {
        if !entry.flags.contains(InterfaceFlags::IFF_UP)
            || entry.flags.contains(InterfaceFlags::IFF_LOOPBACK)
        {
            continue;
        }
        let Some(storage) = entry.address else {
            continue;
        };
        if let Some(v4) = storage.as_sockaddr_in() {
            ips.push(IpAddr::V4(v4.ip()));
        } else if let Some(v6) = storage.as_sockaddr_in6() {
            ips.push(IpAddr::V6(v6.ip()));
        }
    }
    Ok(ips)
}

#[cfg(not(unix))]
fn local_interface_ips() -> Result<Vec<IpAddr>, FabricConfigError> {
    use std::net::{Ipv4Addr, Ipv6Addr};
    let mut ips = Vec::new();
    if let Ok(socket) = std::net::UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)) {
        if socket
            .connect((Ipv4Addr::new(10, 255, 255, 254), 9))
            .is_ok()
        {
            if let Ok(addr) = socket.local_addr() {
                ips.push(addr.ip());
            }
        }
    }
    if let Ok(socket) = std::net::UdpSocket::bind((Ipv6Addr::UNSPECIFIED, 0)) {
        if socket.connect("[fc00::1]:9").is_ok() {
            if let Ok(addr) = socket.local_addr() {
                ips.push(addr.ip());
            }
        }
    }
    Ok(ips)
}
