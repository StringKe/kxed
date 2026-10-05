//! 可信单层代理写入的来源地址。Security 限流、Livecell 准入与 Fly 登录来源共用这一份解析。

use axum::http::HeaderMap;
use std::net::{IpAddr, SocketAddr};

/// `X-Forwarded-For`、`X-Real-IP` 与 `Forwarded` 三个 header 合计最多解析的字节数，超出按取不到处理。
pub const MAX_FORWARDED_HEADER_BYTES: usize = 2_048;

const X_FORWARDED_FOR: &str = "x-forwarded-for";
const X_REAL_IP: &str = "x-real-ip";
const FORWARDED: &str = "forwarded";

/// 只信任一层代理：它追加的是 `X-Forwarded-For` 的最右一项，左侧各项都可能由客户端伪造。
/// 没有 `X-Forwarded-For` 时依次取 `X-Real-IP` 与 `Forwarded` 最后一个元素的 `for=`。
/// 超预算、取不到或无法解析为 IP 时返回 `None`，回落策略由调用方决定。
pub fn forwarded_client(headers: &HeaderMap) -> Option<IpAddr> {
    let mut total = 0_usize;
    for name in [X_FORWARDED_FOR, X_REAL_IP, FORWARDED] {
        for value in headers.get_all(name) {
            total = total
                .checked_add(value.as_bytes().len())
                .filter(|total| *total <= MAX_FORWARDED_HEADER_BYTES)?;
        }
    }
    if let Some(value) = headers.get_all(X_FORWARDED_FOR).iter().next_back() {
        let rightmost = value.to_str().ok()?.rsplit(',').next()?;
        return rightmost.trim().parse().ok();
    }
    if let Some(value) = headers.get(X_REAL_IP) {
        return value.to_str().ok()?.trim().parse().ok();
    }
    let value = headers.get_all(FORWARDED).iter().next_back()?;
    let element = value.to_str().ok()?.rsplit(',').next()?;
    element.split(';').find_map(|pair| {
        let (name, node) = pair.trim().split_once('=')?;
        name.eq_ignore_ascii_case("for")
            .then(|| forwarded_node(node))
            .flatten()
    })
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
    fn real_ip_then_the_last_forwarded_element_are_fallbacks() {
        assert_eq!(client(&[("x-real-ip", " 2001:db8::7 ")]), ip("2001:db8::7"));
        let forwarded = "for=1.1.1.1, proto=https;For=\"[2001:db8::1]:4711\"";
        assert_eq!(client(&[("forwarded", forwarded)]), ip("2001:db8::1"));
        assert_eq!(
            client(&[("forwarded", "for=\"192.0.2.1:80\"")]),
            ip("192.0.2.1")
        );
        assert_eq!(client(&[("forwarded", "for=_hidden")]), None);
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
}
