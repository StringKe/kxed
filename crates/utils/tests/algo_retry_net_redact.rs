use kxed_utils::algo::{
    LruCache, chunk_by_bytes, chunk_by_count, diff_keyed_maps, hrw_rank, hrw_select, stable_bucket,
    stable_percentage,
};
use kxed_utils::net::{
    CidrError, CidrSet, is_loopback_or_link_local, is_private_ip, is_public_unicast, matches_cidr,
    parse_cidr_or_ip, source_prefix,
};
use kxed_utils::redact::{
    DEFAULT_REDACTED_PLACEHOLDER, is_sensitive_header, mask_header_map, mask_header_value,
};
use kxed_utils::retry::{BackoffPolicy, JitterMode, Retryable, TokenBucket, TokenBucketOutcome};
use proptest::prelude::*;
use std::collections::BTreeMap;
use std::net::IpAddr;
use std::time::Duration;

#[test]
fn chunking_hrw_bucketing_and_lru_cache_obey_capacity_and_consistency_rules() {
    let nums = [1, 2, 3, 4, 5];
    assert_eq!(
        chunk_by_count(&nums, 2),
        vec![&[1, 2][..], &[3, 4][..], &[5][..]]
    );
    assert_eq!(chunk_by_count(&nums, 0).len(), 5);

    let words = ["aa", "bbb", "ccccccc", "d", "ee"];
    let batches = chunk_by_bytes(&words, 5, |word| word.len());
    assert_eq!(
        batches,
        vec![&["aa", "bbb"][..], &["ccccccc"][..], &["d", "ee"][..]]
    );

    let nodes = ["node-a", "node-b", "node-c", "node-d"];
    let reversed = ["node-d", "node-c", "node-b", "node-a"];
    let picked = hrw_select(b"room:42", &nodes).unwrap();
    assert_eq!(picked, hrw_select(b"room:42", &reversed).unwrap());
    let ranked = hrw_rank(b"room:42", &nodes, 2);
    assert_eq!(ranked.len(), 2);
    assert_eq!(ranked[0], picked);
    let without_loser: Vec<&str> = nodes
        .iter()
        .copied()
        .filter(|node| node != ranked[1])
        .collect();
    assert_eq!(hrw_select(b"room:42", &without_loser), Some(picked));

    assert_eq!(
        stable_bucket(7, b"user-1", 1_000),
        stable_bucket(7, b"user-1", 1_000)
    );
    assert!(stable_percentage(7, b"user-1") < 100);

    let mut lru = LruCache::new(2);
    assert!(lru.is_empty());
    assert_eq!(lru.insert("a", 1), None);
    assert_eq!(lru.insert("b", 2), None);
    assert_eq!(lru.peek("b"), Some(&2));
    assert_eq!(lru.get("a"), Some(&1));
    assert_eq!(lru.insert("c", 3), None);
    assert!(!lru.contains("b"));
    assert_eq!(lru.get("a"), Some(&1));
    assert_eq!(lru.get("c"), Some(&3));
    assert_eq!(lru.remove("a"), Some(1));
    assert_eq!(lru.len(), 1);
}

#[test]
fn retry_backoff_and_token_bucket_compute_deterministic_delays_and_limits() {
    let policy = BackoffPolicy::new(Duration::from_millis(100), Duration::from_millis(500));
    assert_eq!(policy.raw_delay(0), Duration::from_millis(100));
    assert_eq!(policy.raw_delay(1), Duration::from_millis(200));
    assert_eq!(policy.raw_delay(2), Duration::from_millis(400));
    assert_eq!(policy.raw_delay(3), Duration::from_millis(500));
    assert_eq!(policy.raw_delay(1_000), Duration::from_millis(500));

    let full = policy.with_jitter(JitterMode::Full);
    assert_eq!(full.delay_for_attempt(1, 0.5), Duration::from_millis(100));
    let equal = policy.with_jitter(JitterMode::Equal);
    assert_eq!(equal.delay_for_attempt(1, 0.5), Duration::from_millis(150));

    let mut bucket = TokenBucket::new(2.0, 10.0, 1_000);
    assert!(bucket.allows(1_000));
    assert!(bucket.allows(1_000));
    assert_eq!(
        bucket.acquire(1_000, 1.0),
        TokenBucketOutcome::Rejected {
            retry_after: Duration::from_millis(100),
        }
    );
    assert!(bucket.allows(1_100));

    struct SampleErr(bool);
    impl Retryable for SampleErr {
        fn is_retryable(&self) -> bool {
            self.0
        }
    }
    assert!(SampleErr(true).is_retryable());
    assert_eq!(SampleErr(false).retry_after(), None);
}

#[test]
fn ip_classification_and_cidr_matching_unmap_ipv4_mapped_ipv6_addresses() {
    let parse = |text: &str| text.parse::<IpAddr>().unwrap();
    let set = CidrSet::parse(&["10.0.0.0/8", "2001:db8::/32", "198.51.100.7"]).unwrap();
    assert_eq!(set.len(), 3);
    assert!(set.contains(parse("10.1.2.3")));
    assert!(set.contains(parse("::ffff:10.1.2.3")));
    assert!(set.contains(parse("198.51.100.7")));
    assert!(!set.contains(parse("8.8.8.8")));
    assert!(matches_cidr(parse("192.168.1.9"), "192.168.0.0/16").unwrap());
    assert!(matches!(
        CidrSet::parse(&["invalid/cidr"]),
        Err(CidrError::InvalidCidr(_))
    ));

    assert!(is_private_ip(parse("10.0.0.1")));
    assert!(is_private_ip(parse("100.64.0.1")));
    assert!(is_private_ip(parse("fd12:3456::1")));
    assert!(is_private_ip(parse("::ffff:192.168.1.1")));
    assert!(is_loopback_or_link_local(parse("127.0.0.1")));
    assert!(is_loopback_or_link_local(parse("169.254.169.254")));
    assert!(is_loopback_or_link_local(parse("::ffff:127.0.0.1")));
    assert!(is_loopback_or_link_local(parse("fe80::1")));

    assert!(is_public_unicast(parse("1.1.1.1")));
    assert!(is_public_unicast(parse("2606:4700:4700::1111")));
    assert!(!is_public_unicast(parse("127.0.0.1")));
    assert!(!is_public_unicast(parse("169.254.169.254")));
    assert!(!is_public_unicast(parse("::ffff:10.0.0.1")));
    assert!(!is_public_unicast(parse("2001:db8::1")));
    assert_eq!(source_prefix(parse("::ffff:192.0.2.1")), parse("192.0.2.1"));
    assert_eq!(
        source_prefix(parse("2001:db8:1:2::99")),
        parse("2001:db8:1:2::")
    );
}

#[test]
fn cidr_set_from_networks_merges_adjacent_overlapping_and_boundary_ranges() {
    let parse_ip = |text: &str| text.parse::<IpAddr>().unwrap();
    let raw = [
        "10.0.1.0/24",
        "10.0.0.0/24",
        "10.0.0.128/25",
        "255.255.255.255/32",
        "0.0.0.0/32",
        "::ffff:198.51.100.0/120",
        "2600:9000::/32",
        "2600:9001::/32",
        "ffff:ffff:ffff:ffff:ffff:ffff:ffff:ffff/128",
    ];
    let nets = raw
        .iter()
        .map(|entry| parse_cidr_or_ip(entry).unwrap())
        .collect::<Vec<_>>();
    let set = CidrSet::from_networks(nets);
    assert_eq!(set.len(), raw.len());
    assert!(!set.is_empty());
    assert_eq!(set, CidrSet::parse(&raw).unwrap());

    for hit in [
        "0.0.0.0",
        "10.0.0.0",
        "10.0.0.255",
        "10.0.1.0",
        "10.0.1.255",
        "198.51.100.42",
        "::ffff:198.51.100.42",
        "255.255.255.255",
        "2600:9000::1",
        "2600:9001:ffff::1",
        "ffff:ffff:ffff:ffff:ffff:ffff:ffff:ffff",
    ] {
        assert!(set.contains(parse_ip(hit)), "expected hit: {hit}");
    }
    for miss in [
        "0.0.0.1",
        "9.255.255.255",
        "10.0.2.0",
        "198.51.101.0",
        "255.255.255.254",
        "2600:9002::1",
        "::",
    ] {
        assert!(!set.contains(parse_ip(miss)), "expected miss: {miss}");
    }

    let full_v4 = CidrSet::parse(&["0.0.0.0/0"]).unwrap();
    assert!(full_v4.contains(parse_ip("0.0.0.0")));
    assert!(full_v4.contains(parse_ip("255.255.255.255")));
    assert!(!full_v4.contains(parse_ip("2001:db8::1")));

    let empty = CidrSet::default();
    assert!(empty.is_empty());
    assert_eq!(empty.len(), 0);
    assert!(!empty.contains(parse_ip("0.0.0.0")));
    assert!(!empty.contains(parse_ip("::")));
}

#[test]
fn header_redaction_masks_sensitive_headers_and_url_credentials() {
    assert!(is_sensitive_header("X-Api-Key"));
    assert_eq!(
        mask_header_value("Authorization", "Bearer secret-123"),
        DEFAULT_REDACTED_PLACEHOLDER
    );
    let mut headers = BTreeMap::new();
    headers.insert("X-Api-Key".to_owned(), "secret-123".to_owned());
    headers.insert(
        "Referer".to_owned(),
        "https://user:pass@hook.example.com/in".to_owned(),
    );
    let masked = mask_header_map(&headers);
    assert_eq!(masked["x-api-key"], DEFAULT_REDACTED_PLACEHOLDER);
    assert_eq!(masked["referer"], "https://user:***@hook.example.com/in");
}

proptest! {
    #[test]
    fn keyed_diff_reconstructs_target_map_exactly(
        old in proptest::collection::btree_map("[a-z]{1,4}", any::<i32>(), 0..32),
        new in proptest::collection::btree_map("[a-z]{1,4}", any::<i32>(), 0..32),
    ) {
        let diff = diff_keyed_maps(&old, &new);
        let mut rebuilt: BTreeMap<String, i32> = old.clone();
        for key in &diff.deleted {
            rebuilt.remove(key);
        }
        for (key, value) in &diff.inserted {
            rebuilt.insert(key.clone(), *value);
        }
        for (key, value) in &diff.updated {
            rebuilt.insert(key.clone(), *value);
        }
        prop_assert_eq!(rebuilt, new);
    }

    #[test]
    fn cidr_set_binary_search_matches_linear_scan(
        v4_entries in proptest::collection::vec((any::<u32>(), 0u8..=32), 0..24),
        v6_entries in proptest::collection::vec((any::<u128>(), 0u8..=128), 0..16),
        v4_queries in proptest::collection::vec(any::<u32>(), 1..16),
        v6_queries in proptest::collection::vec(any::<u128>(), 1..16),
    ) {
        let mut raw = Vec::with_capacity(v4_entries.len() + v6_entries.len());
        for (bits, prefix) in v4_entries {
            raw.push(format!("{}/{prefix}", std::net::Ipv4Addr::from(bits)));
        }
        for (bits, prefix) in v6_entries {
            raw.push(format!("{}/{prefix}", std::net::Ipv6Addr::from(bits)));
        }
        let nets = raw
            .iter()
            .map(|entry| parse_cidr_or_ip(entry).unwrap())
            .collect::<Vec<_>>();
        let set = CidrSet::from_networks(nets.clone());
        prop_assert_eq!(set.len(), nets.len());
        prop_assert_eq!(set.is_empty(), nets.is_empty());

        for bits in v4_queries {
            let v4 = std::net::Ipv4Addr::from(bits);
            let expected = nets.iter().any(|net| net.contains(&IpAddr::V4(v4)));
            prop_assert_eq!(set.contains(IpAddr::V4(v4)), expected);
            prop_assert_eq!(set.contains(IpAddr::V6(v4.to_ipv6_mapped())), expected);
        }
        for bits in v6_queries {
            let ip = IpAddr::V6(std::net::Ipv6Addr::from(bits));
            let canonical = ip.to_canonical();
            let expected = nets.iter().any(|net| net.contains(&canonical));
            prop_assert_eq!(set.contains(ip), expected);
        }
    }
}
