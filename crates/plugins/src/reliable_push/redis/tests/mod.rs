use super::*;
use serde_json::json;

mod property;

fn item(seq: u64, n: u64) -> String {
    let body = encode_payload("Msg".to_owned(), json!({ "n": n })).unwrap();
    format!("{seq}:{body}")
}

#[test]
fn encoded_entries_preserve_real_seq_and_legacy_entries_are_skipped() {
    let legacy = r#"{"seq":0,"name":"Old","payload":{"n":1}}"#.to_owned();
    let entries = vec![legacy, item(3, 30), item(4, 40), item(5, 50)];

    let from_zero = replay_from_snapshot(5, Some("ep1"), &entries, 0, None, 10);
    assert!(from_zero.lagged, "seq 1 and 2 were trimmed");
    assert_eq!(
        from_zero.events.iter().map(|e| e.seq).collect::<Vec<_>>(),
        vec![3, 4, 5]
    );

    let caught_up = replay_from_snapshot(5, Some("ep1"), &entries, 2, Some("ep1"), 10);
    assert!(!caught_up.lagged);
    assert_eq!(caught_up.epoch.as_deref(), Some("ep1"));
    assert_eq!(
        caught_up.events.iter().map(|e| e.seq).collect::<Vec<_>>(),
        vec![3, 4, 5]
    );

    let partial = replay_from_snapshot(5, Some("ep1"), &entries, 3, Some("ep1"), 1);
    assert!(partial.lagged, "cut by limit");
    assert_eq!(partial.events.len(), 1);
    assert_eq!(partial.events[0].seq, 4);
}

#[test]
fn resume_from_past_latest_and_reset_topic_report_lagged() {
    let entries = vec![item(3, 30), item(4, 40)];
    for cursor in [5, 100, u64::MAX] {
        let past = replay_from_snapshot(4, Some("ep1"), &entries, cursor, None, 10);
        assert!(past.lagged, "cursor {cursor} > latest 4 must lag");
        assert!(past.events.is_empty());
    }

    let reset = replay_from_snapshot(0, None, &[], 1, None, 10);
    assert!(reset.lagged, "latest == 0 with resume_from > 0 must lag");
    assert!(reset.events.is_empty());

    let only_legacy = vec![r#"{"seq":0,"name":"Old","payload":null}"#.to_owned()];
    let gap = replay_from_snapshot(2, Some("ep1"), &only_legacy, 0, None, 10);
    assert!(
        gap.lagged,
        "seq_key advanced while valid log items are gone"
    );
    assert!(gap.events.is_empty());

    let fresh = replay_from_snapshot(0, None, &[], 0, None, 10);
    assert!(!fresh.lagged);
    assert!(fresh.events.is_empty());
}

#[test]
fn epoch_mismatch_reports_lagged_even_when_seq_catches_up_or_surpasses_cursor() {
    let rebuilt_two = vec![item(1, 10), item(2, 20)];
    let equal_cursor = replay_from_snapshot(2, Some("ep2"), &rebuilt_two, 2, Some("ep1"), 10);
    assert!(equal_cursor.lagged);
    assert!(equal_cursor.events.is_empty());

    let rebuilt_three = vec![item(1, 10), item(2, 20), item(3, 30)];
    let surpassed = replay_from_snapshot(3, Some("ep2"), &rebuilt_three, 2, Some("ep1"), 10);
    assert!(surpassed.lagged);
    assert!(surpassed.events.is_empty());

    let empty_after_expire = replay_from_snapshot(0, None, &[], 2, Some("ep1"), 10);
    assert!(empty_after_expire.lagged);
    assert!(empty_after_expire.events.is_empty());

    let same_epoch = replay_from_snapshot(3, Some("ep2"), &rebuilt_three, 2, Some("ep2"), 10);
    assert!(!same_epoch.lagged);
    assert_eq!(
        same_epoch.events.iter().map(|e| e.seq).collect::<Vec<_>>(),
        vec![3]
    );
}

#[test]
fn redis_ttl_seconds_clamps_subsecond_durations_to_one_second() {
    assert_eq!(ttl_to_redis_secs(Duration::from_millis(250)), 1);
    assert_eq!(ttl_to_redis_secs(Duration::from_secs(300)), 300);
    assert_eq!(ttl_to_redis_secs(Duration::from_secs(86_400)), 86_400);
}

/// 按 Redis Cluster 规范提取首个非空 `{...}` hash tag。
fn cluster_hash_tag(key: &str) -> Option<&str> {
    let start = key.find('{')? + 1;
    let end = key[start..].find('}')?;
    (end > 0).then_some(&key[start..start + end])
}

#[test]
fn seq_and_log_keys_share_identical_cluster_hash_tag_for_any_topic() {
    let topics = [
        "orders",
        "room:42",
        "",
        "a{b}c",
        "}leading{trailing}",
        "percent%7Bescaped%7D",
    ];
    let mut seen_seq = std::collections::BTreeSet::new();
    for topic in topics {
        let seq = seq_key_for("kxed:push:", topic);
        let log = log_key_for("kxed:push:", topic);
        let epoch = epoch_key_for("kxed:push:", topic);
        assert_ne!(seq, log);
        assert_ne!(seq, epoch);
        assert_ne!(log, epoch);
        let seq_tag = cluster_hash_tag(&seq).expect("seq_key must have non-empty hash tag");
        let log_tag = cluster_hash_tag(&log).expect("log_key must have non-empty hash tag");
        let epoch_tag = cluster_hash_tag(&epoch).expect("epoch_key must have non-empty hash tag");
        assert_eq!(seq_tag, log_tag, "topic `{topic}` must map to same slot");
        assert_eq!(
            seq_tag, epoch_tag,
            "topic `{topic}` epoch must map to same slot"
        );
        assert!(
            seen_seq.insert(seq),
            "distinct topic `{topic}` must not collide"
        );
    }
}

#[test]
fn snapshot_window_matches_the_retained_input_sequences() {
    for highest in 1..=5_u64 {
        for mask in 0..1_u64 << highest {
            let retained: Vec<_> = (1..=highest)
                .filter(|seq| mask & (1 << (seq - 1)) != 0)
                .collect();
            let entries: Vec<_> = retained.iter().map(|&seq| item(seq, seq)).collect();
            for after in 0..=highest + 1 {
                for limit in 0..=highest as usize + 1 {
                    for epoch in [None, Some("v1"), Some("v2")] {
                        let valid = epoch != Some("v2") && after <= highest;
                        let expected: Vec<_> = retained
                            .iter()
                            .copied()
                            .filter(|seq| valid && *seq > after)
                            .take(limit)
                            .collect();
                        let complete = valid && expected.iter().copied().eq(after + 1..=highest);
                        let replay = replay_from_snapshot(
                            highest,
                            Some("v1"),
                            &entries,
                            after,
                            epoch,
                            limit,
                        );
                        let actual: Vec<_> = replay.events.iter().map(|event| event.seq).collect();
                        assert_eq!(
                            (actual, replay.lagged),
                            (expected, !complete),
                            "highest={highest} retained={retained:?} after={after} limit={limit} epoch={epoch:?}"
                        );
                    }
                }
            }
        }
    }
}
