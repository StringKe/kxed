use super::{
    AppKey, AppKeyRing, BLIND_INDEX_HEX_LEN, BlindIndexKeyError, BlindIndexKeyRing,
    MIN_APP_KEY_BYTES, MIN_BLIND_INDEX_KEY_BYTES,
};

fn sample_app_key(seed: u8) -> AppKey {
    let mut bytes = [0u8; MIN_APP_KEY_BYTES];
    for (index, slot) in bytes.iter_mut().enumerate() {
        *slot = seed.wrapping_add((index as u8).wrapping_mul(17));
    }
    AppKey::from_bytes(&bytes).unwrap()
}

fn sample_raw_key(seed: u8) -> [u8; MIN_BLIND_INDEX_KEY_BYTES] {
    let mut bytes = [0u8; MIN_BLIND_INDEX_KEY_BYTES];
    for (index, slot) in bytes.iter_mut().enumerate() {
        *slot = seed.wrapping_add((index as u8).wrapping_mul(29));
    }
    bytes
}

#[test]
fn derived_keyring_rotates_with_app_previous_keys_and_isolates_purposes() {
    let old_key = sample_app_key(1);
    let new_key = sample_app_key(9);

    let old_ring = BlindIndexKeyRing::derive_from_app_key(&old_key, "identity.erased").unwrap();
    let old_digest = old_ring.compute("email", "alice@example.com");
    assert_eq!(old_digest.len(), BLIND_INDEX_HEX_LEN);
    assert!(
        old_digest
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    );

    let rotated_app = AppKeyRing::new(new_key.clone(), [old_key]);
    let rotated =
        BlindIndexKeyRing::derive_from_app_keyring(&rotated_app, "identity.erased").unwrap();
    assert_eq!(rotated.len(), 2);
    assert!(!rotated.is_empty());

    let new_digest = rotated.compute("email", "alice@example.com");
    assert_ne!(new_digest, old_digest);

    let candidates = rotated.candidates("email", "alice@example.com");
    assert_eq!(candidates, vec![new_digest.clone(), old_digest.clone()]);
    assert!(rotated.matches("email", "alice@example.com", &new_digest));
    assert!(rotated.matches("email", "alice@example.com", &old_digest));
    assert!(!rotated.matches("email", "bob@example.com", &old_digest));
    assert!(!rotated.matches(
        "email",
        "alice@example.com",
        &old_digest.to_ascii_uppercase()
    ));
    assert!(!rotated.matches("email", "alice@example.com", "short"));

    let other_purpose =
        BlindIndexKeyRing::derive_from_app_keyring(&rotated_app, "identity.lock").unwrap();
    assert_ne!(
        other_purpose.compute("email", "alice@example.com"),
        new_digest
    );
    assert!(!other_purpose.matches("email", "alice@example.com", &new_digest));
}

#[test]
fn independent_keys_prevent_delimiter_collisions_and_redact_debug() {
    let k1 = sample_raw_key(3);
    let k2 = sample_raw_key(7);
    let ring = BlindIndexKeyRing::from_keys(&k1, [&k2]).unwrap();

    // 分隔符注入边界：("a:b", "c") 与 ("a", "b:c")、("a|b", "c") 与 ("a", "b|c")、多段切分必须全不相同。
    let ab_c = ring.compute("a:b", "c");
    let a_bc = ring.compute("a", "b:c");
    assert_ne!(ab_c, a_bc);

    let pipe_left = ring.compute_parts(&["realm|a", "email", "u@example.com"]);
    let pipe_right = ring.compute_parts(&["realm", "a|email", "u@example.com"]);
    assert_ne!(pipe_left, pipe_right);

    let nul_left = ring.compute_parts(&["a\0b", "c"]);
    let nul_right = ring.compute_parts(&["a", "b\0c"]);
    assert_ne!(nul_left, nul_right);

    let empty_one = ring.compute_parts(&[""]);
    let empty_two = ring.compute_parts(&["", ""]);
    assert_ne!(empty_one, empty_two);

    let previous_only = BlindIndexKeyRing::from_keys(&k2, std::iter::empty::<&[u8]>()).unwrap();
    let old_parts_digest = previous_only.compute_parts(&["realm-1", "phone", "+971500000001"]);
    assert!(ring.matches_parts(&["realm-1", "phone", "+971500000001"], &old_parts_digest));

    let debug = format!("{ring:?}");
    assert!(debug.contains("key_count: 2"), "{debug}");
    assert!(!debug.contains(&format!("{k1:?}")));
}

#[test]
fn invalid_purpose_or_short_keys_are_rejected() {
    let app_key = sample_app_key(5);
    assert_eq!(
        BlindIndexKeyRing::derive_from_app_key(&app_key, "   ").unwrap_err(),
        BlindIndexKeyError::EmptyPurpose
    );
    assert_eq!(
        BlindIndexKeyRing::from_keys(&[1u8; 31], std::iter::empty::<&[u8]>()).unwrap_err(),
        BlindIndexKeyError::KeyTooShort {
            min: MIN_BLIND_INDEX_KEY_BYTES,
            actual: 31,
        }
    );
    let ring =
        BlindIndexKeyRing::from_keys(&sample_raw_key(1), std::iter::empty::<&[u8]>()).unwrap();
    assert_eq!(
        ring.with_previous_key(&[2u8; 16]).unwrap_err(),
        BlindIndexKeyError::KeyTooShort {
            min: MIN_BLIND_INDEX_KEY_BYTES,
            actual: 16,
        }
    );
}
