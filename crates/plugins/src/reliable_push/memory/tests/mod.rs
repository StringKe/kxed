use super::*;

mod property;

const DEFAULT_TTL: Duration = Duration::from_secs(60);

#[test]
fn seq_is_per_topic_and_survives_retention_trimming() {
    let push = MemoryPush::new(3, DEFAULT_TTL);
    for n in 1..=5 {
        let (seq, _) = push.record(
            "room.1".to_owned(),
            "Typing".to_owned(),
            serde_json::json!({ "n": n }),
        );
        assert_eq!(seq, n);
    }
    let replay = push.replay_sync("room.1", 0, None, 10);
    assert!(replay.lagged, "seq 1 and 2 fell out of the window");
    assert_eq!(
        replay
            .events
            .iter()
            .map(|event| event.seq)
            .collect::<Vec<_>>(),
        vec![3, 4, 5]
    );
    assert_eq!(
        push.record("room.2".to_owned(), "Typing".to_owned(), Value::Null)
            .0,
        1,
        "each topic has its own sequence"
    );
}

#[test]
fn replay_returns_what_the_client_missed_and_never_repeats() {
    let push = MemoryPush::new(10, DEFAULT_TTL);
    for n in 1..=4 {
        push.record(
            "room.1".to_owned(),
            "Typing".to_owned(),
            serde_json::json!({ "n": n }),
        );
    }
    let replay = push.replay_sync("room.1", 2, None, 10);
    assert!(!replay.lagged);
    assert_eq!(
        replay
            .events
            .iter()
            .map(|event| event.seq)
            .collect::<Vec<_>>(),
        vec![3, 4]
    );
}

#[test]
fn a_replay_cut_by_the_limit_reports_lagged() {
    let push = MemoryPush::new(10, DEFAULT_TTL);
    for n in 1..=5 {
        push.record(
            "room.1".to_owned(),
            "Typing".to_owned(),
            serde_json::json!({ "n": n }),
        );
    }
    let replay = push.replay_sync("room.1", 0, None, 2);
    assert!(replay.lagged, "there are more events than the limit");
    assert_eq!(replay.events.len(), 2);
}

#[test]
fn an_unknown_topic_replays_nothing_from_zero_and_lags_for_nonzero_cursor() {
    let push = MemoryPush::new(10, DEFAULT_TTL);
    assert_eq!(push.replay_sync("room.9", 0, None, 10), Replay::default());
    assert_eq!(
        push.replay_sync("room.9", 1, None, 10),
        Replay {
            events: Vec::new(),
            lagged: true,
            epoch: None,
        }
    );
}

#[test]
fn resume_from_past_latest_reports_lagged_without_overflow() {
    let push = MemoryPush::new(3, DEFAULT_TTL);
    for n in 1..=5 {
        push.record(
            "room.1".to_owned(),
            "Typing".to_owned(),
            serde_json::json!({ "n": n }),
        );
    }
    for cursor in [6, 100, u64::MAX] {
        let replay = push.replay_sync("room.1", cursor, None, 10);
        assert!(replay.lagged, "cursor {cursor} > latest 5 must lag");
        assert!(replay.events.is_empty());
    }
}

#[test]
fn expired_events_are_pruned_and_never_replayed() {
    let push = MemoryPush::new(10, Duration::from_secs(10));
    let start = Instant::now();
    push.record_at(
        "room.1".to_owned(),
        "Typing".to_owned(),
        serde_json::json!({ "n": 1 }),
        start,
    );
    push.record_at(
        "room.1".to_owned(),
        "Typing".to_owned(),
        serde_json::json!({ "n": 2 }),
        start + Duration::from_secs(6),
    );

    let mid = start + Duration::from_secs(11);
    let from_zero = push.replay_at("room.1", 0, None, 10, mid);
    assert!(from_zero.lagged, "seq 1 expired before replay");
    assert_eq!(
        from_zero.events.iter().map(|e| e.seq).collect::<Vec<_>>(),
        vec![2]
    );

    let from_one = push.replay_at("room.1", 1, None, 10, mid);
    assert!(!from_one.lagged);
    assert_eq!(
        from_one.events.iter().map(|e| e.seq).collect::<Vec<_>>(),
        vec![2]
    );

    let after_all = start + Duration::from_secs(20);
    let stale = push.replay_at("room.1", 0, None, 10, after_all);
    assert!(stale.lagged, "all events expired");
    assert!(stale.events.is_empty());

    let caught_up = push.replay_at("room.1", 2, None, 10, after_all);
    assert!(!caught_up.lagged);
    assert!(caught_up.events.is_empty());
}

#[test]
fn topic_cache_evicts_least_recently_written_topics_when_full() {
    let push = MemoryPush::with_limits(4, DEFAULT_TTL, 3);
    for id in ["a", "b", "c"] {
        push.record(id.to_owned(), "Ev".to_owned(), Value::Null);
    }
    push.record("a".to_owned(), "Ev".to_owned(), Value::Null);
    push.record("d".to_owned(), "Ev".to_owned(), Value::Null);
    assert_eq!(
        push.replay_sync("b", 0, None, 10),
        Replay::default(),
        "b was oldest untouched"
    );
    assert_eq!(
        push.replay_sync("a", 0, None, 10).events.len(),
        2,
        "a stayed because it was touched"
    );
    assert_eq!(push.replay_sync("c", 0, None, 10).events.len(), 1);
    assert_eq!(push.replay_sync("d", 0, None, 10).events.len(), 1);
}

#[test]
fn topic_epoch_change_reports_lagged_even_when_new_stream_catches_up_cursor() {
    let first = MemoryPush::new(10, DEFAULT_TTL);
    let (seq1, epoch1) = first.record("room.1".to_owned(), "Ev".to_owned(), Value::Null);
    let (seq2, epoch1_b) = first.record("room.1".to_owned(), "Ev".to_owned(), Value::Null);
    assert_eq!((seq1, seq2), (1, 2));
    assert_eq!(epoch1, epoch1_b);

    // 重建实例：尚未写入时旧 epoch 游标必须报 lagged。
    let rebuilt = MemoryPush::new(10, DEFAULT_TTL);
    let empty = rebuilt.replay_sync("room.1", 2, Some(&epoch1), 10);
    assert!(empty.lagged);
    assert!(empty.events.is_empty());

    // 新实例写入 1、2 追平旧游标，代际不同仍必须报 lagged。
    let (_, epoch2) = rebuilt.record("room.1".to_owned(), "Ev".to_owned(), Value::Null);
    rebuilt.record("room.1".to_owned(), "Ev".to_owned(), Value::Null);
    assert_ne!(epoch1, epoch2);
    let caught_up_stale = rebuilt.replay_sync("room.1", 2, Some(&epoch1), 10);
    assert!(caught_up_stale.lagged);
    assert!(caught_up_stale.events.is_empty());

    // 再写入 3 超过旧游标，旧 epoch 仍必须报 lagged；新 epoch 正常补发 3。
    rebuilt.record("room.1".to_owned(), "Ev".to_owned(), Value::Null);
    let surpassed_stale = rebuilt.replay_sync("room.1", 2, Some(&epoch1), 10);
    assert!(surpassed_stale.lagged);
    assert!(surpassed_stale.events.is_empty());

    let valid = rebuilt.replay_sync("room.1", 2, Some(&epoch2), 10);
    assert!(!valid.lagged);
    assert_eq!(valid.epoch.as_deref(), Some(epoch2.as_str()));
    assert_eq!(
        valid.events.iter().map(|e| e.seq).collect::<Vec<_>>(),
        vec![3]
    );
}

#[test]
fn replay_reports_lag_if_a_resume_cursor_outlives_the_log() {
    for latest in 0_u64..=12 {
        let push = MemoryPush::new(32, DEFAULT_TTL);
        for seq in 1..=latest {
            push.record("demo".to_owned(), "tick".to_owned(), serde_json::json!(seq));
        }
        for after in (0..=latest + 2).chain([u64::MAX - 1, u64::MAX]) {
            let got = push.replay_sync("demo", after, None, 64);
            let expected: Vec<_> = (1..=latest).filter(|s| *s > after).collect();
            let actual: Vec<_> = got.events.iter().map(|e| e.seq).collect();
            assert_eq!(actual, expected);
            assert_eq!(got.lagged, after > latest, "latest={latest}, after={after}");
        }
    }
}
