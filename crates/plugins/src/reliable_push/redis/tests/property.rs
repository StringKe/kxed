//! 属性测试：覆盖 Redis Cluster hash-tag 转义单射性与快照回放同代缺号/代际检测（对应 fix 1c42daa94, f0a919c95）。

use super::super::*;
use crate::proptest_support::run_cases;
use serde_json::json;

fn cluster_hash_tag(key: &str) -> Option<&str> {
    let start = key.find('{')? + 1;
    let end = key[start..].find('}')?;
    (end > 0).then_some(&key[start..start + end])
}

#[test]
fn cluster_hash_tag_is_identical_non_empty_and_injective_for_arbitrary_topics() {
    use crate::redis::fred::util::redis_keyslot;

    const TOPIC_CHARS: &[char] = &[
        'a', 'b', '0', '1', ':', '-', '_', '/', '{', '}', '%', '7', 'B', 'D', '2', '5', ' ', '中',
        '🚀',
    ];
    run_cases(512, 0xc105_7e01, |rng, seed| {
        let prefix = format!("{}:push:", rng.string_from(TOPIC_CHARS, 1, 10));
        let t1 = rng.string_from(TOPIC_CHARS, 0, 24);
        let t2 = rng.string_from(TOPIC_CHARS, 0, 24);

        let seq1 = seq_key_for(&prefix, &t1);
        let log1 = log_key_for(&prefix, &t1);
        let ep1 = epoch_key_for(&prefix, &t1);

        assert_ne!(seq1, log1, "seed={seed} t1={t1:?}");
        assert_ne!(seq1, ep1, "seed={seed} t1={t1:?}");
        assert_ne!(log1, ep1, "seed={seed} t1={t1:?}");

        let expected_tag = format!("topic:{}", escape_hash_tag(&t1));
        assert_eq!(
            cluster_hash_tag(&seq1),
            Some(expected_tag.as_str()),
            "seed={seed} prefix={prefix:?} t1={t1:?}"
        );
        assert_eq!(
            cluster_hash_tag(&log1),
            Some(expected_tag.as_str()),
            "seed={seed} prefix={prefix:?} t1={t1:?}"
        );
        assert_eq!(
            cluster_hash_tag(&ep1),
            Some(expected_tag.as_str()),
            "seed={seed} prefix={prefix:?} t1={t1:?}"
        );
        let slot = redis_keyslot(seq1.as_bytes());
        assert_eq!(slot, redis_keyslot(log1.as_bytes()), "seed={seed}");
        assert_eq!(slot, redis_keyslot(ep1.as_bytes()), "seed={seed}");

        if t1 != t2 {
            assert_ne!(
                seq_key_for(&prefix, &t2),
                seq1,
                "seed={seed} distinct topics collided: {t1:?} vs {t2:?}"
            );
            assert_ne!(
                log_key_for(&prefix, &t2),
                log1,
                "seed={seed} distinct topics collided: {t1:?} vs {t2:?}"
            );
        }
    });
}

#[test]
fn replay_from_snapshot_detects_epoch_mismatch_and_internal_gaps_for_any_window() {
    run_cases(300, 0x9a9_de7e, |rng, seed| {
        let current_seq = rng.range(1, 20) as u64;
        let current_epoch = format!("ep-{}", rng.range(1, 5));
        let mut kept_seqs: Vec<u64> = Vec::new();
        for s in 1..=current_seq {
            if rng.usize(3) != 0 {
                kept_seqs.push(s);
            }
        }
        let entries: Vec<String> = kept_seqs
            .iter()
            .map(|&s| {
                let body = encode_payload("Ev".to_owned(), json!({ "s": s })).unwrap();
                format!("{s}:{body}")
            })
            .collect();

        let after = rng.range(0, (current_seq as usize) + 3) as u64;
        let limit = rng.range(0, 8);
        let client_epoch = match rng.usize(3) {
            0 => None,
            1 => Some(current_epoch.as_str()),
            _ => Some("ep-other"),
        };

        let replay = replay_from_snapshot(
            current_seq,
            Some(current_epoch.as_str()),
            &entries,
            after,
            client_epoch,
            limit,
        );

        // 代际不匹配或游标超前必须标记 lagged 且返回空。
        if client_epoch.is_some_and(|e| e != current_epoch) || after > current_seq {
            assert!(replay.lagged, "seed={seed}");
            assert!(replay.events.is_empty(), "seed={seed}");
            return;
        }
        if after == current_seq {
            assert!(!replay.lagged, "seed={seed}");
            assert!(replay.events.is_empty(), "seed={seed}");
            return;
        }

        // 若 (after..=current_seq) 在返回窗口内存在任何缺失序号，必须判 lagged。
        let returned: Vec<u64> = replay.events.iter().map(|e| e.seq).collect();
        let expected_contiguous = !returned.is_empty()
            && returned[0] == after + 1
            && returned.windows(2).all(|w| w[1] == w[0] + 1);
        let reached_latest = returned.last().copied() == Some(current_seq);
        if !expected_contiguous || !reached_latest {
            assert!(
                replay.lagged,
                "seed={seed} gap or truncation missed: after={after} current={current_seq} kept={kept_seqs:?} returned={returned:?}"
            );
        } else {
            assert!(!replay.lagged, "seed={seed}");
        }
    });
}
