use super::super::{FactPageOptions, SinceCursor};
use proptest::prelude::*;
use sea_orm::prelude::DateTimeUtc;

const MAX_CURSOR_ID_BYTES: usize = 256;

fn utf8_fragment(max_bytes: usize) -> impl Strategy<Value = String> {
    let char_strategy = prop_oneof![
        4 => prop::char::range('a', 'z'),
        2 => prop::char::range('0', '9'),
        1 => prop::sample::select(vec!['_', '-', '.', '/', ':']),
        2 => prop::sample::select(vec!['é', 'ü', 'Ω', '中', '文', '界', '🚀', '🧪']),
    ];
    prop::collection::vec(char_strategy, 0..=max_bytes).prop_map(move |chars| {
        let mut out = String::new();
        for ch in chars {
            if out.len() + ch.len_utf8() > max_bytes {
                break;
            }
            out.push(ch);
        }
        out
    })
}

fn non_colon_utf8_with_exact_min_bytes(
    min_bytes: usize,
    max_bytes: usize,
) -> impl Strategy<Value = String> {
    let char_strategy = prop_oneof![
        3 => prop::char::range('a', 'z'),
        2 => prop::sample::select(vec!['é', '中', '文', '🚀']),
    ];
    prop::collection::vec(char_strategy, 1..=max_bytes).prop_map(move |chars| {
        let mut out = String::new();
        for ch in chars {
            if out.len() + ch.len_utf8() > max_bytes {
                break;
            }
            out.push(ch);
        }
        while out.len() < min_bytes {
            out.push('x');
        }
        out
    })
}

fn arbitrary_timestamp() -> impl Strategy<Value = DateTimeUtc> {
    (-2_208_988_800_i64..=4_102_444_800_i64, 0_u32..1_000_000_u32).prop_map(|(secs, micros)| {
        let nanos = i128::from(secs) * 1_000_000_000 + i128::from(micros) * 1_000;
        DateTimeUtc(
            time::OffsetDateTime::from_unix_timestamp_nanos(nanos)
                .expect("timestamp in 1900..=2100 is valid"),
        )
    })
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 256,
        failure_persistence: None,
        ..ProptestConfig::default()
    })]

    #[test]
    fn from_fact_matches_validate_and_split_equivalence_for_arbitrary_utf8(
        fact in utf8_fragment(300),
        source_id in utf8_fragment(300),
        updated_at in arbitrary_timestamp(),
    ) {
        let combined = format!("{fact}:{source_id}");
        let raw_cursor = SinceCursor::new(updated_at, Some(combined.clone()));
        let expected_ok = raw_cursor.validate().is_ok() && raw_cursor.split_fact_id().is_ok();
        let produced = SinceCursor::from_fact(updated_at, &fact, &source_id);

        prop_assert_eq!(produced.is_ok(), expected_ok);

        if combined.len() > MAX_CURSOR_ID_BYTES {
            prop_assert!(produced.is_err());
            prop_assert!(raw_cursor.validate().is_err());
            prop_assert!(
                FactPageOptions::default()
                    .with_since_cursor(raw_cursor)
                    .validate()
                    .is_err()
            );
        } else if let Ok(cursor) = produced {
            let id = cursor.id.as_deref().expect("from_fact sets id");
            prop_assert!(!id.is_empty());
            prop_assert!(id.len() <= MAX_CURSOR_ID_BYTES);
            prop_assert_eq!(cursor.updated_at, updated_at);
            prop_assert!(cursor.validate().is_ok());
            prop_assert!(
                FactPageOptions::default()
                    .with_since_cursor(cursor.clone())
                    .validate()
                    .is_ok()
            );
            prop_assert!(cursor.split_fact_id().is_ok());

            if !fact.contains(':') {
                prop_assert_eq!(
                    cursor.split_fact_id().expect("valid split"),
                    Some((fact.as_str(), source_id.as_str()))
                );
            }

            let json = serde_json::to_string(&cursor).expect("serialize cursor");
            let roundtrip: SinceCursor = serde_json::from_str(&json).expect("deserialize cursor");
            prop_assert_eq!(&roundtrip, &cursor);
            prop_assert!(roundtrip.validate().is_ok());
        }
    }

    #[test]
    fn multibyte_boundary_around_256_bytes_enforces_byte_limit_not_char_count(
        fact in non_colon_utf8_with_exact_min_bytes(1, 32),
        pad_tail in prop::collection::vec(prop::sample::select(vec!['a', 'é', '中', '🚀']), 0..=16),
        target_bytes in 248_usize..=272_usize,
        updated_at in arbitrary_timestamp(),
    ) {
        let mut source_id = String::new();
        let mut idx = 0;
        let fallback = ['中', 'é', '🚀', 'a'];
        while fact.len() + 1 + source_id.len() < target_bytes {
            let ch = if idx < pad_tail.len() {
                pad_tail[idx]
            } else {
                fallback[idx % fallback.len()]
            };
            idx += 1;
            let remaining = target_bytes - (fact.len() + 1 + source_id.len());
            if ch.len_utf8() <= remaining {
                source_id.push(ch);
            } else {
                source_id.push('a');
            }
        }
        let combined_bytes = fact.len() + 1 + source_id.len();
        prop_assert_eq!(combined_bytes, target_bytes);

        let result = SinceCursor::from_fact(updated_at, &fact, &source_id);
        let raw_cursor = SinceCursor::new(updated_at, Some(format!("{fact}:{source_id}")));
        let receiver_check = FactPageOptions::default()
            .with_since_cursor(raw_cursor)
            .validate();

        if combined_bytes <= MAX_CURSOR_ID_BYTES {
            let cursor = result.expect("<= 256 bytes must succeed");
            prop_assert!(receiver_check.is_ok());
            prop_assert!(cursor.validate().is_ok());
            prop_assert_eq!(
                cursor.split_fact_id().expect("lossless split"),
                Some((fact.as_str(), source_id.as_str()))
            );
        } else {
            // 即使字符数 <= 256，只要 UTF-8 字节数 > 256，生成端与接收端都必须报错。
            prop_assert!(result.is_err());
            prop_assert!(receiver_check.is_err());
        }
    }
}
