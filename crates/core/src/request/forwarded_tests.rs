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
        resolve_forwarded_client(
            &map,
            Some("10.0.0.1".parse().unwrap()),
            true,
            trusted,
            Some(&cf)
        ),
        ip("203.0.113.42")
    );
    assert_eq!(
        resolve_forwarded_client(
            &map,
            Some("198.51.100.2".parse().unwrap()),
            true,
            trusted,
            Some(&cf)
        ),
        ip("198.51.100.2")
    );
    assert_eq!(
        resolve_forwarded_client(&map, None, false, |_| false, Some(&cf)),
        ip("203.0.113.42")
    );
    let mut invalid = HeaderMap::new();
    invalid.append(&cf, "not-an-ip".parse().unwrap());
    invalid.append("x-forwarded-for", "198.51.100.9".parse().unwrap());
    assert_eq!(
        resolve_forwarded_client(
            &invalid,
            Some("10.0.0.1".parse().unwrap()),
            true,
            trusted,
            Some(&cf)
        ),
        None
    );
    let mut duplicate = HeaderMap::new();
    duplicate.append(&cf, "203.0.113.1".parse().unwrap());
    duplicate.append(&cf, "203.0.113.2".parse().unwrap());
    assert_eq!(
        resolve_forwarded_client(
            &duplicate,
            Some("10.0.0.1".parse().unwrap()),
            true,
            trusted,
            Some(&cf)
        ),
        None
    );
    let mut fallback = HeaderMap::new();
    fallback.append("x-forwarded-for", "198.51.100.9, 10.0.0.5".parse().unwrap());
    assert_eq!(
        resolve_forwarded_client(
            &fallback,
            Some("10.0.0.1".parse().unwrap()),
            true,
            trusted,
            Some(&cf)
        ),
        ip("198.51.100.9")
    );
}
