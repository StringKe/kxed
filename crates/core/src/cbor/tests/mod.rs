mod edges;
mod types;

use crate::cbor::{decode, encode_into, reference_decode, reference_encode};
use ciborium::Value;
use proptest::prelude::*;
use serde::de::DeserializeOwned;
use serde::Serialize;
use std::fmt::Debug;

use types::{plain, shape, value, Added, Plain, Shape};

pub(super) fn reference<T: Serialize>(value: &T) -> Vec<u8> {
    let mut bytes = Vec::new();
    ciborium::ser::into_writer(value, &mut bytes).unwrap();
    bytes
}

fn same<T: Debug>(left: &Option<T>, right: &Option<T>) -> bool {
    format!("{left:?}") == format!("{right:?}")
}

fn assert_encodes_like_ciborium<T: Serialize + Debug>(value: &T) {
    let expected = reference(value);
    assert_eq!(
        encode_into(value, vec![9, 9], usize::MAX).unwrap(),
        expected,
        "{value:?}"
    );
    for limit in [
        expected.len().saturating_sub(1),
        expected.len(),
        expected.len() + 1,
    ] {
        let native = encode_into(value, Vec::new(), limit);
        let oracle = reference_encode(value, Vec::new(), limit);
        assert_eq!(native, oracle, "limit {limit} of {value:?}");
        assert_eq!(native.is_err(), expected.len() > limit);
    }
}

fn edit(bytes: &[u8], edits: &[(prop::sample::Index, u8, u8)]) -> Vec<u8> {
    let mut out = bytes.to_vec();
    for (index, byte, kind) in edits {
        if out.is_empty() {
            break;
        }
        let at = index.index(out.len());
        match kind % 4 {
            0 => out[at] = *byte,
            1 => out[at] ^= 1 << (byte % 8),
            2 => out.insert(at, *byte),
            _ => out.truncate(at),
        }
    }
    out
}

pub(super) fn assert_decodes_like_ciborium<T: DeserializeOwned + Debug>(bytes: &[u8]) {
    assert!(
        same(&decode::<T>(bytes), &reference_decode::<T>(bytes)),
        "{bytes:02x?}"
    );
}

fn edits() -> impl Strategy<Value = Vec<(prop::sample::Index, u8, u8)>> {
    proptest::collection::vec(
        (any::<prop::sample::Index>(), any::<u8>(), any::<u8>()),
        0..3,
    )
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(512))]

    #[test]
    fn encoding_is_byte_identical_to_ciborium(plain in plain(), shape in shape(), value in value(true)) {
        assert_encodes_like_ciborium(&plain);
        assert_encodes_like_ciborium(&shape);
        assert_encodes_like_ciborium(&value);
        assert_encodes_like_ciborium(&(plain.id, shape));
    }

    #[test]
    fn decoding_agrees_with_ciborium_on_valid_and_damaged_input(plain in plain(), shape in shape(), value in value(true), edits in edits()) {
        for wire in [reference(&plain), reference(&shape), reference(&value)] {
            for bytes in [wire.clone(), edit(&wire, &edits)] {
                assert_decodes_like_ciborium::<Plain>(&bytes);
                assert_decodes_like_ciborium::<Shape>(&bytes);
                assert_decodes_like_ciborium::<Value>(&bytes);
                assert_decodes_like_ciborium::<Added>(&bytes);
                assert_decodes_like_ciborium::<(u8, String)>(&bytes);
                assert_decodes_like_ciborium::<Option<Vec<u8>>>(&bytes);
                assert_decodes_like_ciborium::<serde_json::Value>(&bytes);
            }
        }
    }

    #[test]
    fn decoding_agrees_with_ciborium_on_arbitrary_bytes(bytes in proptest::collection::vec(any::<u8>(), 0..48)) {
        assert_decodes_like_ciborium::<Plain>(&bytes);
        assert_decodes_like_ciborium::<Shape>(&bytes);
        assert_decodes_like_ciborium::<Value>(&bytes);
        assert_decodes_like_ciborium::<(i128, u128, f64)>(&bytes);
        assert_decodes_like_ciborium::<Vec<u8>>(&bytes);
        assert_decodes_like_ciborium::<String>(&bytes);
    }

    #[test]
    fn valid_values_round_trip_without_the_fallback(plain in plain(), shape in shape()) {
        let bytes = encode_into(&plain, Vec::new(), usize::MAX).unwrap();
        prop_assert!(super::de::decode::<Plain>(&bytes).is_some());
        prop_assert_eq!(format!("{:?}", decode::<Plain>(&bytes).unwrap()), format!("{plain:?}"));
        let bytes = encode_into(&shape, Vec::new(), usize::MAX).unwrap();
        prop_assert_eq!(format!("{:?}", decode::<Shape>(&bytes).unwrap()), format!("{shape:?}"));
    }
}
