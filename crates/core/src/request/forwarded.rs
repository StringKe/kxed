//! 可信代理写入的来源地址。SecurityPlugin 用它还原 `ClientIp`，handler 与其他 plugin 读 `ClientIp`，不直接调用这里。

use axum::http::{HeaderMap, HeaderName, HeaderValue};
use std::net::{IpAddr, Ipv6Addr, SocketAddr};

/// `X-Forwarded-For`、`X-Real-IP` 与 `Forwarded` 三个 header 合计最多解析的字节数，超出按取不到处理。
pub const MAX_FORWARDED_HEADER_BYTES: usize = 2_048;

const X_FORWARDED_FOR: &str = "x-forwarded-for";
const X_REAL_IP: &str = "x-real-ip";
const FORWARDED: &str = "forwarded";

/// 只信任一层代理：它追加的是 `X-Forwarded-For` 的最右一项，左侧各项都可能由客户端伪造。
/// 没有 `X-Forwarded-For` 时取 `Forwarded` 最后一个元素的 `for=`，两者都没有才取 `X-Real-IP`：它只有一项，无法跳过可信代理，排在最后才不会盖过代理写的另外两种头。超预算、取不到或无法解析为 IP 时返回 `None`。
pub fn forwarded_client(headers: &HeaderMap) -> Option<IpAddr> {
    forwarded_client_through(headers, |_| false)
}

/// 多层代理：从右向左跳过 `trusted_proxy` 认可的地址，首个不可信地址即客户端，其左侧各项忽略。
/// 整条链都可信时取最左项；`trusted_proxy` 收到的 IPv4-mapped IPv6 已还原为 IPv4。来源头的取用顺序、字节预算与返回 `None` 的条件同 [`forwarded_client`]，途经任一项无法解析或仅有落在可信网段内的 `X-Real-IP` 时同样返回 `None`。
pub fn forwarded_client_through(
    headers: &HeaderMap,
    trusted_proxy: impl Fn(IpAddr) -> bool,
) -> Option<IpAddr> {
    let mut total = 0_usize;
    for name in [X_FORWARDED_FOR, X_REAL_IP, FORWARDED] {
        for value in headers.get_all(name) {
            total = total
                .checked_add(value.as_bytes().len())
                .filter(|total| *total <= MAX_FORWARDED_HEADER_BYTES)?;
        }
    }
    if headers.contains_key(X_FORWARDED_FOR) {
        let entries = headers.get_all(X_FORWARDED_FOR).iter();
        return rightmost_untrusted(entries, |item| item.trim().parse().ok(), &trusted_proxy);
    }
    if headers.contains_key(FORWARDED) {
        let elements = headers.get_all(FORWARDED).iter();
        return rightmost_untrusted(elements, forwarded_for, &trusted_proxy);
    }
    // 只有一项、无从跳过：多条头无法分辨哪条由代理写入，值是可信代理自己的地址时同样拒绝。
    let mut reals = headers.get_all(X_REAL_IP).iter();
    let real = reals.next()?;
    if reals.next().is_some() {
        return None;
    }
    let real = real
        .to_str()
        .ok()?
        .trim()
        .parse::<IpAddr>()
        .ok()?
        .to_canonical();
    (!trusted_proxy(real)).then_some(real)
}

enum CustomHeaderIp {
    Missing,
    Valid(IpAddr),
    Invalid,
}

fn has_forwarding_headers(headers: &HeaderMap, client_ip_header: Option<&HeaderName>) -> bool {
    headers.contains_key(X_FORWARDED_FOR)
        || headers.contains_key(X_REAL_IP)
        || headers.contains_key(FORWARDED)
        || client_ip_header.is_some_and(|header| headers.contains_key(header))
}

/// 按 `security.trusted_proxy` 还原真实客户端地址：未配可信代理时视对端可信，已配时要求 `peer` 命中 `trusted_proxy`。
/// 对端为回环地址且完全未携带转发头时按本机直连放行；配置了 `client_ip_header` 时严格只认该头，缺失或非法均返 `None`。
pub fn resolve_forwarded_client(
    headers: &HeaderMap,
    peer: Option<IpAddr>,
    trusted_proxies_configured: bool,
    trusted_proxy: impl Fn(IpAddr) -> bool,
    client_ip_header: Option<&HeaderName>,
) -> Option<IpAddr> {
    let canonical_peer = peer.map(|ip| ip.to_canonical());
    if trusted_proxies_configured {
        let peer = canonical_peer?;
        if !trusted_proxy(peer) {
            return Some(peer);
        }
    }
    if let Some(peer) = canonical_peer.filter(|ip| ip.is_loopback()) {
        if !has_forwarding_headers(headers, client_ip_header) {
            return Some(peer);
        }
    }
    if let Some(header) = client_ip_header {
        return match resolve_custom_header(headers, header) {
            CustomHeaderIp::Valid(ip) => Some(ip.to_canonical()),
            CustomHeaderIp::Invalid | CustomHeaderIp::Missing => None,
        };
    }
    if trusted_proxies_configured {
        forwarded_client_through(headers, trusted_proxy)
    } else {
        forwarded_client(headers)
    }
}

fn resolve_custom_header(headers: &HeaderMap, name: &HeaderName) -> CustomHeaderIp {
    let mut values = headers.get_all(name).iter();
    match (values.next(), values.next()) {
        (None, _) => CustomHeaderIp::Missing,
        (Some(value), None) => value
            .to_str()
            .ok()
            .and_then(|raw| parse_single_ip(raw.trim()))
            .map_or(CustomHeaderIp::Invalid, CustomHeaderIp::Valid),
        (Some(_), Some(_)) => CustomHeaderIp::Invalid,
    }
}

fn parse_single_ip(raw: &str) -> Option<IpAddr> {
    if let Ok(ip) = raw.parse::<IpAddr>() {
        return Some(ip);
    }
    if let Ok(addr) = raw.parse::<SocketAddr>() {
        return Some(addr.ip());
    }
    raw.strip_prefix('[')
        .and_then(|inner| inner.strip_suffix(']'))
        .and_then(|inner| inner.parse::<Ipv6Addr>().ok())
        .map(IpAddr::V6)
}

fn rightmost_untrusted<'a>(
    values: impl DoubleEndedIterator<Item = &'a HeaderValue>,
    node: fn(&str) -> Option<IpAddr>,
    trusted_proxy: &impl Fn(IpAddr) -> bool,
) -> Option<IpAddr> {
    let mut leftmost = None;
    for value in values.rev() {
        for item in value.to_str().ok()?.rsplit(',') {
            let address = node(item)?.to_canonical();
            if !trusted_proxy(address) {
                return Some(address);
            }
            leftmost = Some(address);
        }
    }
    leftmost
}

fn forwarded_for(element: &str) -> Option<IpAddr> {
    element.split(';').find_map(|pair| {
        let (name, node) = pair.trim().split_once('=')?;
        name.eq_ignore_ascii_case("for")
            .then(|| forwarded_node(node))
            .flatten()
    })
}

/// 按来源计数的统一口径：IPv4 取单个地址，IPv6 取 /64 前缀，IPv4-mapped IPv6 按其 IPv4 地址。
/// 一台主机通常独占一个 /64，按完整地址计数会被随机后缀绕过；与连接配额同一口径。
pub fn source_prefix(ip: IpAddr) -> IpAddr {
    kxed_utils::net::source_prefix(ip)
}

/// RFC 7239 node：`192.0.2.1`、`"192.0.2.1:80"`、`"[2001:db8::1]:4711"`。
fn forwarded_node(node: &str) -> Option<IpAddr> {
    let node = node.trim().trim_matches('"');
    if let Some(rest) = node.strip_prefix('[') {
        return rest.split(']').next()?.parse().ok();
    }
    node.parse::<IpAddr>()
        .ok()
        .or_else(|| node.parse::<SocketAddr>().ok().map(|address| address.ip()))
}

#[cfg(test)]
#[path = "forwarded_tests.rs"]
mod forwarded_tests;
