//! IP 地址分类、CIDR 匹配与来源前缀聚合，支持自动解包 IPv4-mapped IPv6 以防范 SSRF 绕过。

use ipnet::{IpNet, Ipv4Net};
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

/// 预解析的 IPv4 / IPv6 CIDR 网段集合，按有序合并区间二分查找，匹配时自动将 IPv4-mapped IPv6 归约为规范 IPv4。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CidrSet {
    v4: Vec<(u32, u32)>,
    v6: Vec<(u128, u128)>,
    count: usize,
}

impl CidrSet {
    /// 从字符串切片列表解析 CIDR 集合，裸 IP 自动视为 `/32` 或 `/128`。
    pub fn parse<S: AsRef<str>>(entries: &[S]) -> Result<Self, CidrError> {
        let mut networks = Vec::with_capacity(entries.len());
        for entry in entries {
            networks.push(parse_network(entry.as_ref())?);
        }
        Ok(Self::from_networks(networks))
    }

    /// 从已解析的 [`IpNet`] 迭代器构建 CIDR 集合，自动规范化 IPv4-mapped IPv6 并排序合并区间。
    pub fn from_networks(networks: impl IntoIterator<Item = IpNet>) -> Self {
        let mut v4 = Vec::new();
        let mut v6 = Vec::new();
        let mut count = 0;
        for net in networks {
            count += 1;
            match canonicalize_net(net) {
                IpNet::V4(net) => v4.push((u32::from(net.network()), u32::from(net.broadcast()))),
                IpNet::V6(net) => v6.push((u128::from(net.network()), u128::from(net.broadcast()))),
            }
        }
        Self {
            v4: merge_ranges(v4, |end| end.saturating_add(1)),
            v6: merge_ranges(v6, |end| end.saturating_add(1)),
            count,
        }
    }

    /// 集合是否为空。
    pub fn is_empty(&self) -> bool {
        self.count == 0
    }

    /// 集合内的网段数量。
    pub fn len(&self) -> usize {
        self.count
    }

    /// 判断给定 IP 是否落入集合中任一网段。
    pub fn contains(&self, ip: IpAddr) -> bool {
        match ip.to_canonical() {
            IpAddr::V4(v4) => contains_in(&self.v4, u32::from(v4)),
            IpAddr::V6(v6) => contains_in(&self.v6, u128::from(v6)),
        }
    }
}

/// 解析单个 IP 或 CIDR 字符串并规范化 IPv4-mapped IPv6（裸 IP 自动视为 `/32` 或 `/128`）。
pub fn parse_cidr_or_ip(raw: &str) -> Result<IpNet, CidrError> {
    parse_network(raw)
}

/// 剥离主机字符串首尾空白与成对的 IPv6 方括号（`[::1]` → `::1`）。
pub fn strip_ipv6_brackets(host: &str) -> &str {
    let trimmed = host.trim();
    trimmed
        .strip_prefix('[')
        .and_then(|inner| inner.strip_suffix(']'))
        .unwrap_or(trimmed)
}

/// 按 RFC 3986 拼接 `host:port`（裸 IPv6 地址自动补齐方括号，如 `::1` → `[::1]:8080`）。
pub fn format_host_port(host: &str, port: u16) -> String {
    let trimmed = host.trim();
    if trimmed.contains(':') && !trimmed.starts_with('[') {
        format!("[{trimmed}]:{port}")
    } else {
        format!("{trimmed}:{port}")
    }
}

/// 判定主机字符串是否为回环地址：`localhost`、`localhost.`、`127/8`、`::1` 及 `[::ffff:127.0.0.1]` 等。
pub fn is_loopback_host(host: &str) -> bool {
    let stripped = strip_ipv6_brackets(host);
    if stripped.eq_ignore_ascii_case("localhost") || stripped.eq_ignore_ascii_case("localhost.") {
        return true;
    }
    stripped
        .parse::<IpAddr>()
        .is_ok_and(|ip| ip.to_canonical().is_loopback())
}

/// 判定主机字符串是否为非公网地址：`localhost`/`localhost.` 或任意非公网单播 IP（含 IPv4-mapped / NAT64 / 6to4 / Teredo / ISATAP）。
pub fn is_non_public_host(host: &str) -> bool {
    let stripped = strip_ipv6_brackets(host);
    if stripped.eq_ignore_ascii_case("localhost") || stripped.eq_ignore_ascii_case("localhost.") {
        return true;
    }
    stripped
        .parse::<IpAddr>()
        .is_ok_and(|ip| !is_public_unicast(ip))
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

fn merge_ranges<T: Ord + Copy>(
    mut ranges: Vec<(T, T)>,
    saturating_next: fn(T) -> T,
) -> Vec<(T, T)> {
    ranges.sort_unstable();
    let mut merged: Vec<(T, T)> = Vec::with_capacity(ranges.len());
    for (start, end) in ranges {
        if let Some(last) = merged.last_mut() {
            if start <= saturating_next(last.1) {
                if end > last.1 {
                    last.1 = end;
                }
                continue;
            }
        }
        merged.push((start, end));
    }
    merged
}

fn contains_in<T: Ord + Copy>(ranges: &[(T, T)], target: T) -> bool {
    let idx = ranges.partition_point(|&(start, _)| start <= target);
    idx > 0 && target <= ranges[idx - 1].1
}

fn canonicalize_net(net: IpNet) -> IpNet {
    match net {
        IpNet::V6(v6) if v6.prefix_len() >= 96 => v6
            .addr()
            .to_ipv4_mapped()
            .and_then(|v4| Ipv4Net::new(v4, v6.prefix_len() - 96).ok())
            .map_or(IpNet::V6(v6), IpNet::V4),
        other => other,
    }
}

fn parse_network(raw: &str) -> Result<IpNet, CidrError> {
    let trimmed = raw.trim();
    if let Ok(net) = trimmed.parse::<IpNet>() {
        return Ok(canonicalize_net(net));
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
    // NAT64 (64:ff9b::/96) 与 SIIT IPv4-translated (::ffff:0:0:0/96) 递归校验内嵌 IPv4
    if segments[..6] == [0x64, 0xff9b, 0, 0, 0, 0] || segments[..6] == [0, 0, 0, 0, 0xffff, 0] {
        let [.., w, x, y, z] = v6.octets();
        return is_public_unicast_v4(Ipv4Addr::new(w, x, y, z));
    }
    // 6to4 (2002::/16) 递归校验内嵌 IPv4
    if segments[0] == 0x2002 {
        let [w, x] = segments[1].to_be_bytes();
        let [y, z] = segments[2].to_be_bytes();
        return is_public_unicast_v4(Ipv4Addr::new(w, x, y, z));
    }
    // ISATAP (*:0000:5efe:: / *:0200:5efe::) 若内嵌 IPv4 非公网则拒绝
    if matches!(segments[4], 0x0000 | 0x0200) && segments[5] == 0x5efe {
        let [.., w, x, y, z] = v6.octets();
        if !is_public_unicast_v4(Ipv4Addr::new(w, x, y, z)) {
            return false;
        }
    }
    !(segments[..6] == [0; 6]
        || v6.is_loopback()
        || v6.is_unspecified()
        || v6.is_multicast()
        || is_ipv6_ula(v6)
        || is_ipv6_link_local(v6)
        || is_not_globally_reachable_v6(segments))
}

fn is_not_globally_reachable_v6(segments: [u16; 8]) -> bool {
    let [first, second, third, fourth, ..] = segments;
    (first == 0x64 && second == 0xff9b && third == 1)
        || (first == 0x0100 && second == 0 && third == 0 && fourth == 0)
        || (first == 0x2001 && second < 0x0200)
        || (first == 0x2001 && second == 0x0db8)
        || (first == 0x3fff && second < 0x1000)
        || first == 0x5f00
        || (first & 0xffc0) == 0xfec0
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    proptest! {
        #[test]
        fn proptest_cidr_set_canonicalizes_ipv4_mapped_ipv6_cidrs(
            net_bits in any::<u32>(),
            prefix in 0u8..=32,
            query_bits in any::<u32>(),
        ) {
            let net_v4 = Ipv4Addr::from(net_bits);
            let query_v4 = Ipv4Addr::from(query_bits);
            let v4_cidr = format!("{net_v4}/{prefix}");
            let mapped_cidr = format!("::ffff:{net_v4}/{}", prefix + 96);

            let set_v4 = CidrSet::parse(&[&v4_cidr]).expect("v4 cidr");
            let set_mapped = CidrSet::parse(&[&mapped_cidr]).expect("mapped cidr");

            let expected = matches_cidr(IpAddr::V4(query_v4), &v4_cidr).expect("match");
            prop_assert_eq!(set_v4.contains(IpAddr::V4(query_v4)), expected);
            prop_assert_eq!(set_v4.contains(IpAddr::V6(query_v4.to_ipv6_mapped())), expected);
            prop_assert_eq!(set_mapped.contains(IpAddr::V4(query_v4)), expected);
            prop_assert_eq!(set_mapped.contains(IpAddr::V6(query_v4.to_ipv6_mapped())), expected);
            prop_assert_eq!(
                matches_cidr(IpAddr::V6(query_v4.to_ipv6_mapped()), &mapped_cidr).expect("match"),
                expected
            );
        }
    }
}
