use kxed_utils::algo::{
    chunk_by_bytes, chunk_by_count, diff_keyed_maps, hrw_rank, hrw_select, stable_bucket,
    stable_percentage, LruCache,
};
use kxed_utils::net::{
    is_loopback_or_link_local, is_private_ip, is_public_unicast, matches_cidr, source_prefix,
    CidrError, CidrSet,
};
use kxed_utils::redact::{JsonRedactor, RedactOptions, DEFAULT_REDACTED_PLACEHOLDER};
use kxed_utils::retry::{BackoffPolicy, JitterMode, Retryable, TokenBucket, TokenBucketOutcome};
use proptest::prelude::*;
use serde_json::json;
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
fn json_redactor_masks_keys_paths_urls_and_bounds_depth_and_summary() {
    let options = RedactOptions::default()
        .with_sensitive_paths(["users.*.note", "meta.secret_path"])
        .with_max_string_chars(40)
        .with_max_collection_items(5)
        .with_max_depth(4);
    let redactor = JsonRedactor::new(options);
    let input = json!({
        "Api-Key": "secret-123",
        "dsn": "postgres://root:pw@localhost/db",
        "webhook": "https://user:pass@hook.example.com/in",
        "meta": { "secret_path": "classified" },
        "users": [
            { "name": "alice", "note": "private-note" },
            { "name": "bob", "note": "second-note" },
            { "name": "carol", "note": "third-note" },
            { "name": "dave", "note": "fourth-note" },
            { "name": "erin", "note": "fifth-note" },
            { "name": "frank", "note": "overflow" }
        ]
    });
    let redacted = redactor.redact_value(&input);
    assert_eq!(redacted["Api-Key"], DEFAULT_REDACTED_PLACEHOLDER);
    assert_eq!(redacted["dsn"], DEFAULT_REDACTED_PLACEHOLDER);
    assert_eq!(redacted["webhook"], "https://user:***@hook.example.com/in");
    assert_eq!(
        redacted["meta"]["secret_path"],
        DEFAULT_REDACTED_PLACEHOLDER
    );
    assert_eq!(redacted["users"][0]["note"], DEFAULT_REDACTED_PLACEHOLDER);
    assert_eq!(redacted["users"][5], "...(1 more items)");

    let summary = redactor.summarize_json(&input, 30);
    assert!(summary.ends_with("..."));
    assert!(!summary.contains("secret-123"));
    assert!(!summary.contains("classified"));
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
}

#[cfg(feature = "algo-graph")]
mod graph_cases {
    use kxed_utils::algo::{has_cycle, topological_sort, GraphError, UnionFind};

    #[test]
    fn union_find_merges_groups_and_reports_connected_components() {
        let mut uf = UnionFind::new(6);
        assert_eq!(uf.group_count(), 6);
        assert!(uf.join(0, 1));
        assert!(uf.join(1, 2));
        assert!(!uf.join(0, 2));
        assert!(uf.join(4, 5));
        assert!(uf.is_connected(0, 2));
        assert!(!uf.is_connected(0, 3));
        assert_eq!(uf.group_size(1), 3);
        assert_eq!(uf.group_count(), 3);
        assert_eq!(uf.groups(), vec![vec![0, 1, 2], vec![3], vec![4, 5]]);
    }

    #[test]
    fn topological_sort_produces_lexicographic_order_and_detects_cycles() {
        let nodes = ["kxed", "core", "utils", "duration", "plugins"];
        let edges = [
            ("duration", "utils"),
            ("utils", "core"),
            ("core", "plugins"),
            ("plugins", "kxed"),
        ];
        let order = topological_sort(&nodes, &edges).unwrap();
        assert_eq!(order, vec!["duration", "utils", "core", "plugins", "kxed"]);
        assert!(!has_cycle(&nodes, &edges));

        let cyclic_edges = [("a", "b"), ("b", "c"), ("c", "a")];
        assert!(has_cycle(&["a", "b", "c"], &cyclic_edges));
        assert!(matches!(
            topological_sort(&["a", "b", "c"], &cyclic_edges),
            Err(GraphError::CycleDetected { .. })
        ));
        assert!(matches!(
            topological_sort(&["a"], &[("a", "missing")]),
            Err(GraphError::UnknownNode(_))
        ));
    }
}
