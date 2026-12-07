use kxed_utils::codec::{
    decode_form_component, decode_url_component_strict, encode_url_component,
    is_well_formed_percent_encoded, parse_form_urlencoded, EncodingError,
};
use kxed_utils::col::{
    chunk_vec, group_by, json_deep_merge, json_get_path, key_by, partition_map, pluck, unique_by,
};
use kxed_utils::net::{
    format_host_port, is_loopback_host, is_non_public_host, is_public_unicast, strip_ipv6_brackets,
};
use kxed_utils::text::{
    after, before, between, ends_with_any, escape_html, escape_html_text, escape_xml,
    join_non_empty, sanitize_filename, sanitize_filename_ascii, starts_with_any, to_camel_case,
    to_kebab_case, to_pascal_case, to_snake_case, to_title_case, truncate_chars,
};
use proptest::prelude::*;
use serde_json::json;
use std::borrow::Cow;
use std::collections::HashSet;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

fn private_ipv4_strategy() -> impl Strategy<Value = Ipv4Addr> {
    prop_oneof![
        // Loopback 127.0.0.0/8
        (any::<u8>(), any::<u8>(), any::<u8>()).prop_map(|(b, c, d)| Ipv4Addr::new(127, b, c, d)),
        // RFC 1918: 10.0.0.0/8
        (any::<u8>(), any::<u8>(), any::<u8>()).prop_map(|(b, c, d)| Ipv4Addr::new(10, b, c, d)),
        // RFC 1918: 172.16.0.0/12
        (16u8..=31u8, any::<u8>(), any::<u8>()).prop_map(|(b, c, d)| Ipv4Addr::new(172, b, c, d)),
        // RFC 1918: 192.168.0.0/16
        (any::<u8>(), any::<u8>()).prop_map(|(c, d)| Ipv4Addr::new(192, 168, c, d)),
        // Link-local 169.254.0.0/16
        (any::<u8>(), any::<u8>()).prop_map(|(c, d)| Ipv4Addr::new(169, 254, c, d)),
        // CGNAT 100.64.0.0/10
        (64u8..=127u8, any::<u8>(), any::<u8>()).prop_map(|(b, c, d)| Ipv4Addr::new(100, b, c, d)),
    ]
}

proptest! {
    #[test]
    fn net_ssrf_non_public_v4_and_embedded_v6_are_always_rejected(v4 in private_ipv4_strategy()) {
        let [a, b, c, d] = v4.octets();
        let hi = u16::from_be_bytes([a, b]);
        let lo = u16::from_be_bytes([c, d]);

        // Raw IPv4 & IPv4-mapped IPv6 (::ffff:a.b.c.d)
        let mapped_host = format!("[::ffff:{v4}]");
        prop_assert!(!is_public_unicast(IpAddr::V4(v4)));
        prop_assert!(!is_public_unicast(IpAddr::V6(v4.to_ipv6_mapped())));
        prop_assert!(is_non_public_host(&v4.to_string()));
        prop_assert!(is_non_public_host(&mapped_host));

        // NAT64 (64:ff9b::/96)
        let nat64 = Ipv6Addr::new(0x0064, 0xff9b, 0, 0, 0, 0, hi, lo);
        prop_assert!(!is_public_unicast(IpAddr::V6(nat64)));

        // SIIT IPv4-translated (::ffff:0:0:0/96)
        let siit = Ipv6Addr::new(0, 0, 0, 0, 0xffff, 0, hi, lo);
        prop_assert!(!is_public_unicast(IpAddr::V6(siit)));

        // 6to4 (2002::/16)
        let six_to_four = Ipv6Addr::new(0x2002, hi, lo, 0, 0, 0, 0, 1);
        prop_assert!(!is_public_unicast(IpAddr::V6(six_to_four)));

        // ISATAP (*:0000:5efe:: & *:0200:5efe::)
        let isatap_0 = Ipv6Addr::new(0x2606, 0x4700, 0, 0, 0x0000, 0x5efe, hi, lo);
        let isatap_2 = Ipv6Addr::new(0x2606, 0x4700, 0, 0, 0x0200, 0x5efe, hi, lo);
        prop_assert!(!is_public_unicast(IpAddr::V6(isatap_0)));
        prop_assert!(!is_public_unicast(IpAddr::V6(isatap_2)));
    }

    #[test]
    fn net_ssrf_ula_link_local_and_teredo_v6_are_always_rejected(
        tail in any::<[u16; 6]>(),
        ula_prefix in 0xfc00u16..=0xfdffu16,
        ll_prefix in 0xfe80u16..=0xfebfu16,
    ) {
        let ula = Ipv6Addr::new(ula_prefix, tail[0], tail[1], tail[2], tail[3], tail[4], tail[5], 1);
        let link_local = Ipv6Addr::new(ll_prefix, tail[0], tail[1], tail[2], tail[3], tail[4], tail[5], 1);
        let teredo = Ipv6Addr::new(0x2001, 0x0000, tail[0], tail[1], tail[2], tail[3], tail[4], tail[5]);
        let zero_prefix = Ipv6Addr::new(0, 0, 0, 0, 0, 0, tail[0], tail[1]);

        prop_assert!(!is_public_unicast(IpAddr::V6(ula)));
        prop_assert!(!is_public_unicast(IpAddr::V6(link_local)));
        prop_assert!(!is_public_unicast(IpAddr::V6(teredo)));
        prop_assert!(!is_public_unicast(IpAddr::V6(zero_prefix)));
    }

    #[test]
    fn text_escape_html_and_xml_never_emit_raw_special_chars(input in ".*") {
        let html = escape_html(&input);
        prop_assert!(!html.contains(['<', '>', '"', '\'']));

        let xml = escape_xml(&input);
        prop_assert!(!xml.contains(['<', '>', '"', '\'']));

        let html_text = escape_html_text(&input);
        prop_assert!(!html_text.contains(['<', '>']));

        if !input.contains(['&', '<', '>', '"', '\'']) {
            prop_assert!(matches!(html, Cow::Borrowed(_)));
            prop_assert!(matches!(xml, Cow::Borrowed(_)));
        }
    }

    #[test]
    fn text_case_conversions_are_closed_and_idempotent(input in ".*") {
        let snake = to_snake_case(&input);
        prop_assert!(snake.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_'));
        prop_assert_eq!(to_snake_case(&snake), snake);

        let kebab = to_kebab_case(&input);
        prop_assert!(kebab.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'));
        prop_assert_eq!(to_kebab_case(&kebab), kebab);

        let camel = to_camel_case(&input);
        prop_assert!(camel.bytes().all(|b| b.is_ascii_alphanumeric()));
        let camel_twice = to_camel_case(&camel);
        prop_assert_eq!(to_camel_case(&camel_twice), camel_twice);

        let pascal = to_pascal_case(&input);
        prop_assert!(pascal.bytes().all(|b| b.is_ascii_alphanumeric()));
        let pascal_twice = to_pascal_case(&pascal);
        prop_assert_eq!(to_pascal_case(&pascal_twice), pascal_twice);
    }

    #[test]
    fn text_truncate_chars_never_panics_and_respects_bounds(input in ".*", limit in 0usize..128usize) {
        let truncated = truncate_chars(&input, limit);
        prop_assert!(input.starts_with(truncated));
        prop_assert!(truncated.chars().count() <= limit);
    }

    #[test]
    fn text_sanitize_filename_removes_traversal_and_control_chars(
        raw in ".*",
        max_chars in 8usize..64usize,
    ) {
        let safe = sanitize_filename(&raw, "file.bin", max_chars);
        prop_assert!(!safe.is_empty());
        prop_assert!(!safe.starts_with('.'));
        prop_assert!(!safe.contains(['/', '\\']));
        prop_assert!(!safe.chars().any(char::is_control));
        prop_assert!(safe.chars().count() <= max_chars);

        let ascii = sanitize_filename_ascii(&raw, "file.bin", max_chars);
        prop_assert!(!ascii.is_empty());
        prop_assert!(!ascii.starts_with('.'));
        prop_assert!(ascii.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-')));
        prop_assert!(ascii.chars().count() <= max_chars);
    }

    #[test]
    fn codec_url_component_round_trips_arbitrary_utf8(input in ".*") {
        let encoded = encode_url_component(&input);
        prop_assert!(is_well_formed_percent_encoded(&encoded));
        let decoded = decode_url_component_strict(&encoded).expect("valid percent encoding");
        prop_assert_eq!(decoded, input);
    }

    #[test]
    fn codec_strict_decode_rejects_malformed_percent_escapes(
        prefix in "[a-zA-Z0-9_-]{0,16}",
        suffix in "[g-zG-Z_-]{0,16}",
        bad in prop_oneof![
            Just("%".to_owned()),
            Just("%2".to_owned()),
            Just("%zz".to_owned()),
            Just("%G0".to_owned()),
            Just("%0Z".to_owned()),
        ],
    ) {
        let candidate = if bad.len() < 3 {
            format!("{prefix}{bad}")
        } else {
            format!("{prefix}{bad}{suffix}")
        };
        prop_assert!(!is_well_formed_percent_encoded(&candidate));
        prop_assert!(matches!(
            decode_url_component_strict(&candidate),
            Err(EncodingError::InvalidPercentEncoding(_))
        ));
    }

    #[test]
    fn col_group_by_conserves_total_count(items in prop::collection::vec((0u8..16u8, any::<i32>()), 0..100)) {
        let total = items.len();
        let grouped = group_by(items, |(k, _)| *k);
        let summed: usize = grouped.values().map(Vec::len).sum();
        prop_assert_eq!(summed, total);
        for (key, bucket) in &grouped {
            prop_assert!(bucket.iter().all(|(k, _)| k == key));
        }
    }

    #[test]
    fn col_unique_by_preserves_first_occurrence_order(items in prop::collection::vec((0u8..12u8, any::<i32>()), 0..100)) {
        let deduped = unique_by(items.clone(), |(k, _)| *k);
        let mut seen = HashSet::new();
        for (k, _) in &deduped {
            prop_assert!(seen.insert(*k));
        }
        let mut expected = Vec::new();
        let mut expected_seen = HashSet::new();
        for item in items {
            if expected_seen.insert(item.0) {
                expected.push(item);
            }
        }
        prop_assert_eq!(deduped, expected);
    }

    #[test]
    fn col_chunk_vec_flatten_equals_original(
        items in prop::collection::vec(any::<i32>(), 0..120),
        chunk_size in 0usize..32usize,
    ) {
        let chunks = chunk_vec(items.clone(), chunk_size);
        let effective = chunk_size.max(1);
        for chunk in &chunks {
            prop_assert!(!chunk.is_empty());
            prop_assert!(chunk.len() <= effective);
        }
        let flattened: Vec<i32> = chunks.into_iter().flatten().collect();
        prop_assert_eq!(flattened, items);
    }
}

#[test]
fn net_text_codec_and_col_unit_examples() {
    assert!(is_loopback_host("localhost"));
    assert!(is_loopback_host("LOCALHOST."));
    assert!(is_loopback_host("[::1]"));
    assert!(is_loopback_host("[::ffff:127.0.0.1]"));
    assert!(!is_loopback_host("8.8.8.8"));
    assert_eq!(strip_ipv6_brackets(" [::1] "), "::1");
    assert_eq!(format_host_port("::1", 8080), "[::1]:8080");
    assert_eq!(format_host_port("[::1]", 8080), "[::1]:8080");
    assert_eq!(format_host_port("example.com", 443), "example.com:443");

    assert_eq!(to_snake_case("HTTPServerConfig"), "http_server_config");
    assert_eq!(to_kebab_case("userProfileID"), "user-profile-id");
    assert_eq!(to_camel_case("user_profile_id"), "userProfileId");
    assert_eq!(to_pascal_case("user-profile-id"), "UserProfileId");
    assert_eq!(to_title_case("hello_world_api"), "Hello World Api");
    assert_eq!(join_non_empty(["a", "", "  ", "b", "c"], ", "), "a, b, c");
    assert_eq!(after("user@example.com", "@"), Some("example.com"));
    assert_eq!(before("user@example.com", "@"), Some("user"));
    assert_eq!(between("hello [kxed] world", "[", "]"), Some("kxed"));
    assert!(starts_with_any(
        "https://kxed.dev",
        &["http://", "https://"]
    ));
    assert!(ends_with_any("report.tar.gz", &[".zip", ".tar.gz"]));

    assert_eq!(
        decode_form_component("hello+world%21").unwrap(),
        "hello world!"
    );
    assert_eq!(
        parse_form_urlencoded("a=1+2&b=%E4%B8%AD%E6%96%87&flag").unwrap(),
        vec![
            ("a".to_owned(), "1 2".to_owned()),
            ("b".to_owned(), "中文".to_owned()),
            ("flag".to_owned(), String::new()),
        ]
    );

    let indexed = key_by([("a", 1), ("b", 2), ("a", 3)], |(k, _)| *k);
    assert_eq!(indexed.get("a"), Some(&("a", 3)));
    assert_eq!(pluck([(1, "x"), (2, "y")], |(_, v)| v), vec!["x", "y"]);
    let (evens, odds) = partition_map(1..=5, |n| if n % 2 == 0 { Ok(n) } else { Err(n) });
    assert_eq!(evens, vec![2, 4]);
    assert_eq!(odds, vec![1, 3, 5]);

    let mut base = json!({"a": {"x": 1, "y": 2}, "items": [{"id": 10}, {"id": 20}]});
    json_deep_merge(&mut base, &json!({"a": {"y": 9, "z": 3}}));
    assert_eq!(json_get_path(&base, "a.x"), Some(&json!(1)));
    assert_eq!(json_get_path(&base, "a.y"), Some(&json!(9)));
    assert_eq!(json_get_path(&base, "a.z"), Some(&json!(3)));
    assert_eq!(json_get_path(&base, "items.1.id"), Some(&json!(20)));
}
