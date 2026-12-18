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

fn resolve(headers: &HeaderMap, peer: Option<IpAddr>, name: &HeaderName) -> Option<IpAddr> {
    let trusted =
        |addr: IpAddr| addr.is_loopback() || matches!(addr, IpAddr::V4(v4) if v4.octets()[0] == 10);
    resolve_forwarded_client(headers, peer, true, trusted, Some(name))
}

#[test]
fn resolve_forwarded_client_prefers_custom_header_and_blocks_invalid_fallback() {
    let cf = HeaderName::from_static("cf-connecting-ip");
    let peer = ip("10.0.0.1");
    let mut map = HeaderMap::new();
    map.insert("x-forwarded-for", "198.51.100.9, 10.0.0.5".parse().unwrap());
    assert_eq!(resolve(&map, peer, &cf), None);
    assert_eq!(
        resolve_forwarded_client(&map, None, false, |_| false, Some(&cf)),
        None
    );

    for (value, expected) in [("203.0.113.42", ip("203.0.113.42")), ("not-an-ip", None)] {
        map.insert(&cf, value.parse().unwrap());
        assert_eq!(resolve(&map, peer, &cf), expected, "{value}");
        assert_eq!(resolve(&map, ip("198.51.100.2"), &cf), ip("198.51.100.2"));
        assert_eq!(
            resolve_forwarded_client(&map, None, false, |_| false, Some(&cf)),
            expected
        );
    }
    map.clear();
    map.append(&cf, "203.0.113.1".parse().unwrap());
    map.append(&cf, "203.0.113.2".parse().unwrap());
    assert_eq!(resolve(&map, peer, &cf), None);
}

#[test]
fn resolve_forwarded_client_parses_ip_port_and_ipv6_port_in_custom_header() {
    let cf = HeaderName::from_static("cloudfront-viewer-address");
    let peer = ip("127.0.0.1");
    let mut map = HeaderMap::new();
    map.insert(&cf, "[2001:db8::42]:54321".parse().unwrap());
    assert_eq!(resolve(&map, peer, &cf), ip("2001:db8::42"));
    map.remove(&cf);
    map.insert(
        "x-forwarded-for",
        "87.200.63.144, 15.158.218.104".parse().unwrap(),
    );
    let real = HeaderName::from_static("x-real-ip");
    map.insert(&real, "87.200.63.144".parse().unwrap());
    assert_eq!(resolve(&map, peer, &real), ip("87.200.63.144"));
    map.remove(&real);
    for (raw, expected) in [
        ("87.200.63.144:54321", ip("87.200.63.144")),
        ("[2001:db8::42]:54321", ip("2001:db8::42")),
        ("87.200.63.144:99999", None),
        ("87.200.63.144:abc", None),
        ("[2001:db8::42]:", None),
    ] {
        map.insert(&cf, raw.parse().unwrap());
        assert_eq!(resolve(&map, peer, &cf), expected, "{raw}");
        assert_eq!(resolve(&map, ip("198.51.100.88"), &cf), ip("198.51.100.88"));
        assert_eq!(
            resolve_forwarded_client(&map, None, false, |_| false, Some(&cf)),
            expected
        );
    }
}

proptest::proptest! {
    #[test]
    fn client_address_is_independent_of_port_and_forwarded_chain(
        v4 in proptest::arbitrary::any::<[u8; 4]>(),
        v6 in proptest::arbitrary::any::<[u8; 16]>(),
        port in proptest::arbitrary::any::<u16>(),
        hop in proptest::option::of(proptest::arbitrary::any::<[u8; 4]>()),
    ) {
        let trusted = ip("::ffff:127.0.0.1");
        let peer = ip("198.51.100.88");
        let v4 = std::net::Ipv4Addr::from(v4);
        for addr in [IpAddr::V4(v4), IpAddr::V6(v4.to_ipv6_mapped()), IpAddr::from(v6)] {
            let expected = Some(addr.to_canonical());
            for name in ["cloudfront-viewer-address", "x-real-ip", "cf-connecting-ip"] {
                let name = HeaderName::from_static(name);
                let mut headers = HeaderMap::new();
                if let Some(hop) = hop {
                    let chain = format!("{}, 127.0.0.1", std::net::Ipv4Addr::from(hop));
                    headers.insert("x-forwarded-for", chain.parse().unwrap());
                }
                for value in [addr.to_string(), SocketAddr::new(addr, port).to_string()] {
                    headers.insert(&name, value.parse().unwrap());
                    proptest::prop_assert_eq!(resolve(&headers, trusted, &name), expected);
                    proptest::prop_assert_eq!(resolve(&headers, peer, &name), peer);
                    proptest::prop_assert_eq!(resolve(&headers, None, &name), None);
                }
                headers.append(&name, "203.0.113.2".parse().unwrap());
                proptest::prop_assert_eq!(resolve(&headers, trusted, &name), None);
            }
        }
    }
}

#[test]
fn loopback_direct_without_forwarding_headers_is_allowed_while_missing_custom_header_fails_closed()
{
    let x_real_ip = HeaderName::from_static("x-real-ip");
    let trusted =
        |addr: IpAddr| addr.is_loopback() || addr == "10.0.0.1".parse::<IpAddr>().unwrap();
    let empty = HeaderMap::new();

    for (raw, expected) in [
        ("127.0.0.1", "127.0.0.1"),
        ("::1", "::1"),
        ("::ffff:127.0.0.1", "127.0.0.1"),
    ] {
        let peer: IpAddr = raw.parse().unwrap();
        assert_eq!(
            resolve_forwarded_client(&empty, Some(peer), true, trusted, Some(&x_real_ip)),
            ip(expected),
            "{raw} with client_ip_header"
        );
        assert_eq!(
            resolve_forwarded_client(&empty, Some(peer), true, trusted, None),
            ip(expected),
            "{raw} without client_ip_header"
        );
    }
    assert_eq!(
        resolve_forwarded_client(
            &empty,
            Some("10.0.0.1".parse().unwrap()),
            true,
            trusted,
            Some(&x_real_ip)
        ),
        None
    );

    for (header, value) in [
        ("x-forwarded-for", "203.0.113.10"),
        ("forwarded", "for=203.0.113.10"),
    ] {
        let mut proxied = HeaderMap::new();
        proxied.append(header, value.parse().unwrap());
        assert_eq!(
            resolve_forwarded_client(
                &proxied,
                Some("127.0.0.1".parse().unwrap()),
                true,
                trusted,
                Some(&x_real_ip)
            ),
            None,
            "carrying {header} without configured client_ip_header must fail closed"
        );
    }
}
