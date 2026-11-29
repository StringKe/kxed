//! IP 地址分类、CIDR 匹配与来源前缀聚合，支持自动解包 IPv4-mapped IPv6 以防范 SSRF 绕过。

use ipnet::IpNet;
use std::fmt;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

/// CIDR 字符串解析错误。
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum CidrError {
    /// 输入既不是合法 CIDR 网段也不是合法单 IP。
    InvalidCidr(String),
}

impl fmt::Display for CidrError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidCidr(text) => write!(formatter, "invalid cidr or ip: {text}"),
        }
    }
}

impl std::error::Error for CidrError {}

/// 预解析的 IPv4 / IPv6 CIDR 网段集合，匹配时自动将 IPv4-mapped IPv6 归约为规范 IPv4。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CidrSet {
    networks: Vec<IpNet>,
}

impl CidrSet {
    /// 从字符串切片列表解析 CIDR 集合，裸 IP 自动视为 `/32` 或 `/128`。
    pub fn parse<S: AsRef<str>>(entries: &[S]) -> Result<Self, CidrError> {
        let mut networks = Vec::with_capacity(entries.len());
        for entry in entries {
            networks.push(parse_network(entry.as_ref())?);
        }
        Ok(Self { networks })
    }

    /// 集合是否为空。
    pub fn is_empty(&self) -> bool {
        self.networks.is_empty()
    }

    /// 集合内的网段数量。
    pub fn len(&self) -> usize {
        self.networks.len()
    }

    /// 判断给定 IP 是否落入集合中任一网段。
    pub fn contains(&self, ip: IpAddr) -> bool {
        let canonical = ip.to_canonical();
        self.networks.iter().any(|net| net.contains(&canonical))
    }
}

/// 判断单个 IP 是否匹配指定 CIDR（或单 IP 字符串）。
pub fn matches_cidr(ip: IpAddr, cidr: &str) -> Result<bool, CidrError> {
    let network = parse_network(cidr)?;
    Ok(network.contains(&ip.to_canonical()))
}

/// 判定是否为私网地址：RFC 1918、RFC 6598 CGNAT (`100.64.0.0/10`) 与 IPv6 ULA (`fc00::/7`)。
pub fn is_private_ip(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(v4) => v4.is_private() || is_shared_cgnat(v4),
        IpAddr::V6(v6) => is_ipv6_ula(v6),
    }
}

/// 判定是否为回环或链路本地地址：`127/8`、`169.254/16`、`::1`、`fe80::/10`。
pub fn is_loopback_or_link_local(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(v4) => v4.is_loopback() || v4.is_link_local(),
        IpAddr::V6(v6) => v6.is_loopback() || is_ipv6_link_local(v6),
    }
}

/// 判定是否为可路由公网单播地址（排除私网、回环、链路本地、未指定、广播、组播、文档与保留网段）。
pub fn is_public_unicast(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(v4) => is_public_unicast_v4(v4),
        IpAddr::V6(v6) => is_public_unicast_v6(v6),
    }
}

/// 按来源聚合的统一前缀：IPv4 取原地址，IPv6 取 `/64` 前缀，IPv4-mapped IPv6 归约为 IPv4。
pub fn source_prefix(ip: IpAddr) -> IpAddr {
    match ip.to_canonical() {
        IpAddr::V6(v6) => IpAddr::V6(Ipv6Addr::from(u128::from(v6) & !u128::from(u64::MAX))),
        v4 => v4,
    }
}

fn parse_network(raw: &str) -> Result<IpNet, CidrError> {
    let trimmed = raw.trim();
    if let Ok(net) = trimmed.parse::<IpNet>() {
        return Ok(net);
    }
    if let Ok(ip) = trimmed.parse::<IpAddr>() {
        return Ok(IpNet::from(ip.to_canonical()));
    }
    Err(CidrError::InvalidCidr(trimmed.to_owned()))
}

fn is_shared_cgnat(v4: Ipv4Addr) -> bool {
    let [first, second, ..] = v4.octets();
    first == 100 && (second & 0b1100_0000) == 64
}

fn is_ipv6_ula(v6: Ipv6Addr) -> bool {
    (v6.segments()[0] & 0xfe00) == 0xfc00
}

fn is_ipv6_link_local(v6: Ipv6Addr) -> bool {
    (v6.segments()[0] & 0xffc0) == 0xfe80
}

fn is_public_unicast_v4(v4: Ipv4Addr) -> bool {
    let [a, b, c, _] = v4.octets();
    let is_this_network = a == 0;
    let is_ietf_protocol = a == 192 && b == 0 && c == 0;
    let is_benchmarking = a == 198 && (b & 0xfe) == 18;
    let is_reserved = a >= 240;
    !(v4.is_private()
        || v4.is_loopback()
        || v4.is_link_local()
        || v4.is_broadcast()
        || v4.is_documentation()
        || v4.is_multicast()
        || v4.is_unspecified()
        || is_shared_cgnat(v4)
        || is_this_network
        || is_ietf_protocol
        || is_benchmarking
        || is_reserved)
}

fn is_public_unicast_v6(v6: Ipv6Addr) -> bool {
    let segments = v6.segments();
    let is_documentation = segments[0] == 0x2001 && segments[1] == 0x0db8;
    let is_discard =
        segments[0] == 0x0100 && segments[1] == 0 && segments[2] == 0 && segments[3] == 0;
    let is_site_local = (segments[0] & 0xffc0) == 0xfec0;
    !(v6.is_loopback()
        || v6.is_unspecified()
        || v6.is_multicast()
        || is_ipv6_ula(v6)
        || is_ipv6_link_local(v6)
        || is_documentation
        || is_discard
        || is_site_local)
}
