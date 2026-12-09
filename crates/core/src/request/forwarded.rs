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

/// 按 `security.trusted_proxy` 统一规则还原真实客户端地址，确保准入层、维护白名单与 `SecurityPlugin` 得出一致结论。
///
/// - `trusted_proxies_configured` 为 `false` 时将连接对端视作唯一可信代理；
/// - 为 `true` 时要求 `peer` 存在且命中 `trusted_proxy`，否则直接返回规范化后的 `peer`；
/// - 对端可信且配置了 `client_ip_header`（如 `CF-Connecting-IP`、`Ali-CDN-Real-IP`）时优先读取该头中的单个合法 IP；
///   头缺失时回退到标准转发头（`X-Forwarded-For`、`Forwarded`、`X-Real-IP`）；
///   头存在但重复或无法解析时直接返回 `None`，不回退标准转发头。
pub fn resolve_forwarded_client(
    headers: &HeaderMap,
    peer: Option<IpAddr>,
    trusted_proxies_configured: bool,
    trusted_proxy: impl Fn(IpAddr) -> bool,
    client_ip_header: Option<&HeaderName>,
) -> Option<IpAddr> {
    if !trusted_proxies_configured {
        if let Some(header) = client_ip_header {
            match resolve_custom_header(headers, header) {
                CustomHeaderIp::Valid(ip) => return Some(ip.to_canonical()),
                CustomHeaderIp::Invalid => return None,
                CustomHeaderIp::Missing => {}
            }
        }
        return forwarded_client(headers);
    }
    let peer = peer?.to_canonical();
    if !trusted_proxy(peer) {
        return Some(peer);
    }
    if let Some(header) = client_ip_header {
        match resolve_custom_header(headers, header) {
            CustomHeaderIp::Valid(ip) => return Some(ip.to_canonical()),
            CustomHeaderIp::Invalid => return None,
            CustomHeaderIp::Missing => {}
        }
    }
    forwarded_client_through(headers, trusted_proxy)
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
mod tests {
    use super::*;

    fn client(headers: &[(&'static str, &str)]) -> Option<IpAddr> {
        let mut map = HeaderMap::new();
        for (name, value) in headers {
            map.append(*name, value.parse().unwrap());
        }
        forwarded_client(&map)
    }

    fn ip(value: &str) -> Option<IpAddr> {
        Some(value.parse().unwrap())
    }

    #[test]
    fn the_rightmost_forwarded_for_entry_wins_over_other_headers() {
        let headers = [
            ("x-forwarded-for", "1.1.1.1"),
            ("x-forwarded-for", "6.6.6.6, 10.0.0.9 "),
            ("x-real-ip", "7.7.7.7"),
            ("forwarded", "for=8.8.8.8"),
        ];
        assert_eq!(client(&headers), ip("10.0.0.9"));
    }

    #[test]
    fn the_last_forwarded_element_then_real_ip_are_fallbacks() {
        assert_eq!(client(&[("x-real-ip", " 2001:db8::7 ")]), ip("2001:db8::7"));
        let forwarded = "for=1.1.1.1, proto=https;For=\"[2001:db8::1]:4711\"";
        assert_eq!(client(&[("forwarded", forwarded)]), ip("2001:db8::1"));
        assert_eq!(
            client(&[("forwarded", "for=\"192.0.2.1:80\"")]),
            ip("192.0.2.1")
        );
        assert_eq!(client(&[("forwarded", "for=_hidden")]), None);
    }

    fn through(headers: &[(&'static str, &str)]) -> Option<IpAddr> {
        let mut map = HeaderMap::new();
        for (name, value) in headers {
            map.append(*name, value.parse().unwrap());
        }
        forwarded_client_through(&map, |ip| match ip {
            IpAddr::V4(v4) => v4.octets()[0] == 10,
            IpAddr::V6(v6) => v6.segments()[..3] == [0x2001, 0xdb8, 0xff],
        })
    }

    #[test]
    fn trusted_hops_are_skipped_from_the_right_and_spoofed_left_entries_are_never_read() {
        let chain = [
            ("x-forwarded-for", "6.6.6.6, 203.0.113.7"),
            ("x-forwarded-for", "10.0.0.5"),
        ];
        assert_eq!(through(&chain), ip("203.0.113.7"));
        assert_eq!(
            through(&[(
                "x-forwarded-for",
                "garbage, 203.0.113.7, 10.1.1.1, 10.0.0.5"
            )]),
            ip("203.0.113.7")
        );
        assert_eq!(
            through(&[("x-forwarded-for", "203.0.113.7, ::ffff:10.0.0.5")]),
            ip("203.0.113.7")
        );
        assert_eq!(
            through(&[("x-forwarded-for", "10.9.9.9, 10.0.0.5")]),
            ip("10.9.9.9")
        );
        assert_eq!(
            through(&[("x-forwarded-for", "203.0.113.7, not-an-ip, 10.0.0.5")]),
            None
        );
        let forwarded =
            "for=6.6.6.6, for=\"[2001:db8:1::7]:4711\";proto=https, for=\"[2001:db8:ff::2]\"";
        assert_eq!(through(&[("forwarded", forwarded)]), ip("2001:db8:1::7"));
        assert_eq!(through(&[("x-real-ip", "203.0.113.7")]), ip("203.0.113.7"));
        assert_eq!(
            client(&[("x-forwarded-for", "203.0.113.7, 10.0.0.5")]),
            ip("10.0.0.5")
        );
    }

    /// 只写 `X-Real-IP` 的内层代理把上一层代理的地址写进去时，取不到来源，不把全部客户端算成一个代理地址。
    #[test]
    fn a_real_ip_inside_the_trusted_networks_is_not_a_client() {
        assert_eq!(through(&[("x-real-ip", "10.0.0.5")]), None);
        assert_eq!(through(&[("x-real-ip", "::ffff:10.0.0.5")]), None);
        assert_eq!(through(&[("x-real-ip", "2001:db8:ff::2")]), None);
        assert_eq!(client(&[("x-real-ip", "10.0.0.5")]), ip("10.0.0.5"));
        assert_eq!(
            client(&[("x-real-ip", "6.6.6.6"), ("x-real-ip", "203.0.113.7")]),
            None
        );
        assert_eq!(
            through(&[("x-forwarded-for", "::ffff:203.0.113.7, 10.0.0.5")]),
            ip("203.0.113.7")
        );
    }

    #[test]
    fn a_client_supplied_real_ip_never_overrides_the_proxy_written_forwarded() {
        let forged = [
            ("x-real-ip", "6.6.6.6"),
            ("forwarded", "for=203.0.113.7, for=10.0.0.5"),
        ];
        assert_eq!(through(&forged), ip("203.0.113.7"));
        assert_eq!(client(&forged), ip("10.0.0.5"));
        let forged_trusted = [("x-real-ip", "6.6.6.6"), ("forwarded", "for=10.0.0.5")];
        assert_eq!(through(&forged_trusted), ip("10.0.0.5"));
    }

    #[test]
    fn source_prefix_groups_ipv6_by_64_and_unmaps_ipv4() {
        let prefix = |value: &str| source_prefix(value.parse().unwrap());
        assert_eq!(prefix("2001:db8:1:2::7"), prefix("2001:db8:1:2:ffff::1"));
        assert_ne!(prefix("2001:db8:1:2::7"), prefix("2001:db8:1:3::7"));
        assert_eq!(prefix("2001:db8:1:2::7"), ip("2001:db8:1:2::").unwrap());
        assert_eq!(prefix("::ffff:192.0.2.1"), ip("192.0.2.1").unwrap());
        assert_eq!(prefix("192.0.2.1"), ip("192.0.2.1").unwrap());
    }

    #[test]
    fn missing_unparsable_or_oversized_headers_yield_none() {
        assert_eq!(client(&[]), None);
        assert_eq!(client(&[("x-forwarded-for", "1.1.1.1, not-an-ip")]), None);
        let padding = format!("1.1.1.1,{}", " ".repeat(MAX_FORWARDED_HEADER_BYTES));
        assert_eq!(client(&[("x-forwarded-for", &padding)]), None);
        let half = "a".repeat(MAX_FORWARDED_HEADER_BYTES / 2);
        let split_budget = [
            ("x-forwarded-for", "1.1.1.1"),
            ("x-real-ip", half.as_str()),
            ("forwarded", half.as_str()),
        ];
        assert_eq!(client(&split_budget), None);
    }

    #[test]
    fn resolve_forwarded_client_prefers_custom_header_and_blocks_invalid_fallback() {
        let cf = HeaderName::from_static("cf-connecting-ip");
        let trusted = |addr: IpAddr| match addr {
            IpAddr::V4(v4) => v4.octets()[0] == 10,
            IpAddr::V6(_) => false,
        };
        let mut map = HeaderMap::new();
        map.append(&cf, "203.0.113.42".parse().unwrap());
        map.append("x-forwarded-for", "198.51.100.9".parse().unwrap());

        assert_eq!(
            resolve_forwarded_client(&map, Some("10.0.0.1".parse().unwrap()), true, trusted, Some(&cf)),
            ip("203.0.113.42")
        );
        // 不可信对端忽略自定义头与 XFF，直接返回对端 IP
        assert_eq!(
            resolve_forwarded_client(&map, Some("198.51.100.2".parse().unwrap()), true, trusted, Some(&cf)),
            ip("198.51.100.2")
        );
        // 未配置 cidrs 时同样优先自定义头
        assert_eq!(
            resolve_forwarded_client(&map, None, false, |_| false, Some(&cf)),
            ip("203.0.113.42")
        );
        // 自定义头出现非法值或重复值时返回 None，不回退 XFF
        let mut invalid = HeaderMap::new();
        invalid.append(&cf, "not-an-ip".parse().unwrap());
        invalid.append("x-forwarded-for", "198.51.100.9".parse().unwrap());
        assert_eq!(
            resolve_forwarded_client(&invalid, Some("10.0.0.1".parse().unwrap()), true, trusted, Some(&cf)),
            None
        );
        let mut duplicate = HeaderMap::new();
        duplicate.append(&cf, "203.0.113.1".parse().unwrap());
        duplicate.append(&cf, "203.0.113.2".parse().unwrap());
        assert_eq!(
            resolve_forwarded_client(&duplicate, Some("10.0.0.1".parse().unwrap()), true, trusted, Some(&cf)),
            None
        );
        // 自定义头缺失时回退标准转发头
        let mut fallback = HeaderMap::new();
        fallback.append("x-forwarded-for", "198.51.100.9, 10.0.0.5".parse().unwrap());
        assert_eq!(
            resolve_forwarded_client(&fallback, Some("10.0.0.1".parse().unwrap()), true, trusted, Some(&cf)),
            ip("198.51.100.9")
        );
    }
}
