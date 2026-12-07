use kxed_utils::url::{UrlBuilder, UrlError};
use proptest::prelude::*;
use std::net::Ipv6Addr;

fn malformed_ipv6_strategy() -> impl Strategy<Value = String> {
    prop_oneof![
        Just(":::".to_owned()),
        Just("a::b::c".to_owned()),
        Just("1:2:3:4:5:6:7:8:9".to_owned()),
        Just("1:2:3:4:5:6:7".to_owned()),
        Just("::1::2".to_owned()),
        Just("2001:db8:::1".to_owned()),
        Just("gggg::1".to_owned()),
        Just("12345::1".to_owned()),
        Just(":1".to_owned()),
        Just("1:".to_owned()),
        Just("".to_owned()),
        "[0-9a-fA-F]{1,4}::[0-9a-fA-F]{1,4}::[0-9a-fA-F]{1,4}",
        ":{3,6}",
        "[0-9a-fA-F]{5,8}::[0-9a-fA-F]{1,4}",
    ]
}

fn format_expanded_ipv6(addr: Ipv6Addr, uppercase: bool) -> String {
    let segs = addr.segments();
    if uppercase {
        format!(
            "{:04X}:{:04X}:{:04X}:{:04X}:{:04X}:{:04X}:{:04X}:{:04X}",
            segs[0], segs[1], segs[2], segs[3], segs[4], segs[5], segs[6], segs[7]
        )
    } else {
        format!(
            "{:04x}:{:04x}:{:04x}:{:04x}:{:04x}:{:04x}:{:04x}:{:04x}",
            segs[0], segs[1], segs[2], segs[3], segs[4], segs[5], segs[6], segs[7]
        )
    }
}

proptest! {
    #[test]
    fn url_builder_rejects_malformed_ipv6_literals(bad in malformed_ipv6_strategy()) {
        prop_assume!(bad.parse::<Ipv6Addr>().is_err());
        let raw = format!("http://[{bad}]/path");
        let err = UrlBuilder::parse(&raw).unwrap_err();
        prop_assert!(
            matches!(err, UrlError::InvalidHost(_)),
            "expected InvalidHost for {raw:?}, got {err:?}"
        );
    }

    #[test]
    fn url_builder_canonicalizes_ipv6_and_matches_same_origin(
        segments in any::<[u16; 8]>(),
        scheme_idx in 0usize..2usize,
        port in prop::option::of(1u16..=65535u16),
    ) {
        let addr = Ipv6Addr::from(segments);
        let scheme = if scheme_idx == 0 { "http" } else { "https" };
        let canonical_host = format!("[{addr}]");
        let expanded_upper = format_expanded_ipv6(addr, true);
        let expanded_lower = format_expanded_ipv6(addr, false);

        let port_suffix = port.map(|p| format!(":{p}")).unwrap_or_default();
        let u_canonical = UrlBuilder::parse(&format!("{scheme}://{canonical_host}{port_suffix}/a")).unwrap();
        let u_upper = UrlBuilder::parse(&format!("{scheme}://[{expanded_upper}]{port_suffix}/b")).unwrap();
        let u_lower = UrlBuilder::parse(&format!("{scheme}://[{expanded_lower}]{port_suffix}/c")).unwrap();
        let mut u_built = UrlBuilder::new().scheme(scheme).host(&expanded_upper).path("/d");
        if let Some(p) = port {
            u_built = u_built.port(p);
        }

        prop_assert_eq!(u_canonical.host_str(), Some(canonical_host.as_str()));
        prop_assert_eq!(u_upper.host_str(), Some(canonical_host.as_str()));
        prop_assert_eq!(u_lower.host_str(), Some(canonical_host.as_str()));
        prop_assert_eq!(u_built.host_str(), Some(canonical_host.as_str()));

        prop_assert!(u_canonical.is_same_origin_as(&u_upper));
        prop_assert!(u_canonical.is_same_origin_as(&u_lower));
        prop_assert!(u_canonical.is_same_origin_as(&u_built));
        prop_assert!(u_upper.is_same_origin_as(&u_lower));

        let other_scheme = if scheme == "http" { "https" } else { "http" };
        let u_other_scheme = UrlBuilder::parse(&format!("{other_scheme}://{canonical_host}{port_suffix}/a")).unwrap();
        prop_assert!(!u_canonical.is_same_origin_as(&u_other_scheme));
    }
}

#[test]
fn url_builder_ipv6_loopback_variants_are_same_origin() {
    let a = UrlBuilder::parse("https://[::1]:443/api").unwrap();
    let b = UrlBuilder::parse("https://[0::1]/other").unwrap();
    let c = UrlBuilder::parse("https://[0000:0000:0000:0000:0000:0000:0000:0001]/z").unwrap();
    assert_eq!(a.host_str(), Some("[::1]"));
    assert_eq!(b.host_str(), Some("[::1]"));
    assert_eq!(c.host_str(), Some("[::1]"));
    assert!(a.is_same_origin_as(&b));
    assert!(b.is_same_origin_as(&c));
    assert!(a.is_same_origin_as(&c));
    assert!(UrlBuilder::parse("http://[:::]").is_err());
    assert!(UrlBuilder::parse("http://[a::b::c]").is_err());
}

mod snowflake_proptest {
    use kxed_utils::id::{
        IdError, SnowflakeConfig, SnowflakeGenerator, SnowflakeId, DEFAULT_EPOCH_MS, MAX_SEQUENCE,
        MAX_TIMESTAMP_OFFSET_MS,
    };
    use proptest::prelude::*;
    use std::collections::{HashSet, VecDeque};
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::{Arc, Mutex};

    #[derive(Clone, Debug)]
    enum ClockEvent {
        Forward(u64),
        SmallRollback(u64),
        LargeRollback(u64),
        Burst(u16),
        StalePreempt(u64),
    }

    fn clock_event_strategy() -> impl Strategy<Value = ClockEvent> {
        prop_oneof![
            (0u64..=50u64).prop_map(ClockEvent::Forward),
            (1u64..=5u64).prop_map(ClockEvent::SmallRollback),
            (6u64..=500u64).prop_map(ClockEvent::LargeRollback),
            (1u16..=32u16).prop_map(ClockEvent::Burst),
            (10u64..=200u64).prop_map(ClockEvent::StalePreempt),
        ]
    }

    proptest! {
        #[test]
        fn snowflake_monotonic_under_random_rollbacks_bursts_and_preemptions(
            events in prop::collection::vec(clock_event_strategy(), 1..80),
            node_id in 0u16..=1023u16,
        ) {
            let base_ms = DEFAULT_EPOCH_MS + 1_000_000;
            let wall = Arc::new(AtomicU64::new(base_ms));
            let queued_reads: Arc<Mutex<VecDeque<u64>>> = Arc::new(Mutex::new(VecDeque::new()));

            let wall_reader = Arc::clone(&wall);
            let queue_reader = Arc::clone(&queued_reads);
            let config = SnowflakeConfig::new(node_id)
                .unwrap()
                .with_max_backward_drift_ms(5);
            let generator = SnowflakeGenerator::with_clock(config, move || {
                if let Some(sample) = queue_reader.lock().unwrap().pop_front() {
                    return sample;
                }
                wall_reader.load(Ordering::SeqCst)
            })
            .unwrap();

            let mut prev: Option<SnowflakeId> = None;
            let mut seen = HashSet::new();

            for event in events {
                let calls = match event {
                    ClockEvent::Forward(delta) => {
                        wall.fetch_add(delta, Ordering::SeqCst);
                        1
                    }
                    ClockEvent::SmallRollback(drift) => {
                        let cur = wall.load(Ordering::SeqCst);
                        wall.store(cur.saturating_sub(drift).max(DEFAULT_EPOCH_MS), Ordering::SeqCst);
                        1
                    }
                    ClockEvent::LargeRollback(drift) => {
                        let cur = wall.load(Ordering::SeqCst);
                        wall.store(cur.saturating_sub(drift).max(DEFAULT_EPOCH_MS), Ordering::SeqCst);
                        1
                    }
                    ClockEvent::Burst(count) => usize::from(count),
                    ClockEvent::StalePreempt(lag) => {
                        let cur = wall.load(Ordering::SeqCst);
                        let stale = cur.saturating_sub(lag).max(DEFAULT_EPOCH_MS);
                        let mut q = queued_reads.lock().unwrap();
                        q.push_back(stale);
                        q.push_back(cur);
                        1
                    }
                };
                for _ in 0..calls {
                    let id = generator.next_id();
                    prop_assert_eq!(id.node_id(), node_id);
                    if let Some(last) = prev {
                        prop_assert!(id > last, "non-monotonic ID: prev={last:?}, cur={id:?}");
                    }
                    prop_assert!(seen.insert(id), "duplicate ID detected: {id:?}");
                    prev = Some(id);
                }
            }
        }
    }

    #[test]
    fn snowflake_refuses_to_wrap_at_max_timestamp_and_max_sequence() {
        let max_unix_ms = DEFAULT_EPOCH_MS + MAX_TIMESTAMP_OFFSET_MS;
        let config = SnowflakeConfig::new(42).unwrap();
        let generator = SnowflakeGenerator::with_clock(config, move || max_unix_ms).unwrap();

        let mut last = None;
        for seq in 0..=MAX_SEQUENCE {
            let id = generator.try_next_id().unwrap();
            assert_eq!(id.timestamp_ms(), MAX_TIMESTAMP_OFFSET_MS);
            assert_eq!(id.sequence(), seq);
            if let Some(prev) = last {
                assert!(id > prev);
            }
            last = Some(id);
        }

        // 4097th call via try_next_id returns TimestampOutOfRange without wrapping
        let err = generator.try_next_id().unwrap_err();
        assert!(matches!(err, IdError::TimestampOutOfRange { .. }));

        // next_id must NOT wrap to (MAX_TIMESTAMP_OFFSET_MS, 0) and emit duplicates
        let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _ = generator.next_id();
        }));
        assert!(
            panicked.is_err(),
            "next_id must panic instead of wrapping at (MAX_TIMESTAMP_OFFSET_MS, MAX_SEQUENCE)"
        );
    }
}
