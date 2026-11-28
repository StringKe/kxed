use super::types::{Added, Lenient, Shape};
use super::{assert_decodes_like_ciborium, reference};
use crate::cbor::{decode, encode_into, EncodeFailure};
use bytes::Bytes;
use ciborium::Value;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[test]
fn text_around_the_scratch_boundary_matches_ciborium() {
    for length in [4094, 4095, 4096, 4097, 4098, 8191, 8192, 8193] {
        for glyph in ["a", "\u{e9}", "\u{4e2d}", "\u{1f600}"] {
            let text = glyph.repeat(length / glyph.len() + 1);
            let wire = reference(&text);
            assert_decodes_like_ciborium::<String>(&wire);
            assert_decodes_like_ciborium::<Value>(&wire);
            assert_decodes_like_ciborium::<BTreeMap<String, u8>>(&reference(&BTreeMap::from([(
                text.clone(),
                1u8,
            )])));
            let mut broken = wire.clone();
            let last = broken.len() - 1;
            broken[last] = 0xff;
            assert_decodes_like_ciborium::<String>(&broken);
            broken.truncate(broken.len() - 2);
            assert_decodes_like_ciborium::<String>(&broken);
        }
    }
}

/// 只经 `deserialize_str` 读文本：超过 scratch 长度的字符串在 ciborium 里是错误，字段名与变体名同理。
#[derive(Debug)]
struct ShortOnly;

impl<'de> Deserialize<'de> for ShortOnly {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Text;
        impl serde::de::Visitor<'_> for Text {
            type Value = ShortOnly;
            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("text")
            }
            fn visit_str<E>(self, _: &str) -> Result<ShortOnly, E> {
                Ok(ShortOnly)
            }
        }
        deserializer.deserialize_str(Text)
    }
}

#[test]
fn text_beyond_the_scratch_length_is_only_accepted_where_ciborium_accepts_it() {
    for length in [4095, 4096, 4097, 5000] {
        let text = "k".repeat(length);
        assert_decodes_like_ciborium::<ShortOnly>(&reference(&text));
        assert_decodes_like_ciborium::<Lenient>(&reference(&BTreeMap::from([(text.clone(), 1u8)])));
        assert_decodes_like_ciborium::<Shape>(&reference(&text));
        assert_decodes_like_ciborium::<Shape>(&reference(&BTreeMap::from([(text, 1u8)])));
    }
}

#[test]
fn byte_strings_decode_as_bytes_or_as_a_sequence_like_ciborium() {
    for length in [0, 1, 4095, 4096, 4097, 9000] {
        let wire = reference(&Bytes::from(vec![7u8; length]));
        assert_decodes_like_ciborium::<Bytes>(&wire);
        assert_decodes_like_ciborium::<Vec<u8>>(&wire);
        assert_decodes_like_ciborium::<Value>(&wire);
        assert_decodes_like_ciborium::<Vec<u8>>(&reference(&vec![7u8; length]));
    }
}

#[test]
fn nesting_depth_at_the_recursion_limit_matches_ciborium() {
    for depth in [1usize, 255, 256, 257, 300] {
        let mut wire = vec![0x81; depth];
        wire.push(0x00);
        assert_decodes_like_ciborium::<Value>(&wire);
        assert_decodes_like_ciborium::<serde_json::Value>(&wire);
    }
}

#[test]
fn shapes_outside_the_fast_path_fall_back_to_ciborium() {
    let cases: [&[u8]; 8] = [
        &[0x9f, 0x01, 0x02, 0xff],
        &[0xbf, 0x61, 0x61, 0x01, 0xff],
        &[0x7f, 0x61, 0x61, 0x61, 0x62, 0xff],
        &[0xc1, 0x1a, 0x51, 0x4b, 0x67, 0xb0],
        &[0xc2, 0x41, 0x01],
        &[0xc3, 0x5f, 0xff],
        &[0xf9, 0x3c, 0x00],
        &[0xf8, 0x20],
    ];
    for wire in cases {
        assert_decodes_like_ciborium::<Value>(wire);
        assert_decodes_like_ciborium::<i128>(wire);
        assert_decodes_like_ciborium::<u64>(wire);
        assert_decodes_like_ciborium::<f64>(wire);
        assert_decodes_like_ciborium::<String>(wire);
    }
    assert_eq!(decode::<f64>(&[0xf9, 0x3c, 0x00]), Some(1.0));
    assert_eq!(
        decode::<Value>(&[0xc1, 0x01]),
        Some(Value::Tag(1, Box::new(Value::Integer(1.into()))))
    );
    assert_eq!(decode::<i128>(&[0xc3, 0x5f, 0xff]), None);
}

#[test]
fn added_and_removed_fields_stay_compatible() {
    #[derive(Serialize)]
    struct Before {
        id: u64,
        gone: (u8, String),
    }
    let wire = encode_into(
        &Before {
            id: 5,
            gone: (1, "x".into()),
        },
        Vec::new(),
        usize::MAX,
    )
    .unwrap();
    assert_eq!(
        decode::<Added>(&wire).map(|a| (a.id, a.extra.len())),
        Some((5, 0))
    );
}

#[test]
fn golden_bytes_pin_the_wire_format() {
    let value = (
        1u64,
        "kxed",
        -7i64,
        1.5f64,
        0.1f64,
        1.5f32,
        None::<u8>,
        Some(true),
        u128::MAX,
        i128::MIN,
    );
    let wire = encode_into(&value, Vec::new(), usize::MAX).unwrap();
    assert_eq!(wire, reference(&value));
    let pinned = format!(
        "8a01646b78656426f93e00fb3fb999999999999af93e00f6f5c250{}c3507f{}",
        "ff".repeat(16),
        "ff".repeat(15)
    );
    assert_eq!(const_hex::encode(&wire), pinned);
}

#[test]
fn encoding_over_the_limit_is_too_large_and_unencodable_values_are_invalid() {
    assert_eq!(
        encode_into(&"x".repeat(64), Vec::new(), 16),
        Err(EncodeFailure::TooLarge)
    );
    struct Broken;
    impl Serialize for Broken {
        fn serialize<S: serde::Serializer>(&self, _: S) -> Result<S::Ok, S::Error> {
            Err(serde::ser::Error::custom("cannot encode"))
        }
    }
    assert!(
        matches!(encode_into(&Broken, Vec::new(), 64), Err(EncodeFailure::Invalid(message)) if message.contains("cannot encode"))
    );
}

#[test]
fn truncated_huge_containers_clamp_size_hint_instead_of_overallocating() {
    struct Probe;
    impl<'de> serde::de::Visitor<'de> for Probe {
        type Value = usize;
        fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            formatter.write_str("seq or map")
        }
        fn visit_seq<A: serde::de::SeqAccess<'de>>(self, mut seq: A) -> Result<usize, A::Error> {
            let hinted = seq.size_hint().unwrap_or(0);
            assert!(hinted <= 1024, "seq size_hint leaked {hinted}");
            let _ = seq.next_element::<u8>()?;
            Ok(hinted)
        }
        fn visit_map<A: serde::de::MapAccess<'de>>(self, mut map: A) -> Result<usize, A::Error> {
            let hinted = map.size_hint().unwrap_or(0);
            assert!(hinted <= 1024, "map size_hint leaked {hinted}");
            let _ = map.next_entry::<u8, u8>()?;
            Ok(hinted)
        }
    }
    struct Guarded;
    impl<'de> Deserialize<'de> for Guarded {
        fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
            deserializer.deserialize_any(Probe).map(|_| Guarded)
        }
    }
    let huge_array = [0x9b, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x01];
    let huge_map = [
        0xbb, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x01, 0x02,
    ];
    assert!(decode::<Guarded>(&huge_array).is_none());
    assert!(decode::<Guarded>(&huge_map).is_none());
    assert!(decode::<Vec<u64>>(&huge_array).is_none());
}
