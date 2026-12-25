use super::{
    AppCtxCrypto, AppKey, AppKeyRing, Crypto, CryptoError, MIN_APP_KEY_BYTES,
    SECRET_CIPHERTEXT_PREFIX, decrypt_secret, decrypt_secret_with_aad, encrypt_secret,
    encrypt_secret_with_aad, is_encrypted_secret, mask_secret,
};
use crate::plugin::AppState;
use crate::{AppCtx, ConfigLoader, ConfigRepository};
use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use proptest::prelude::*;

fn ctx_from_repo(repo: ConfigRepository) -> AppCtx {
    let state = AppState::default();
    state.insert("test", repo).unwrap();
    AppCtx::new(state)
}

fn test_key(seed: u8) -> AppKey {
    let bytes: Vec<u8> = (0..MIN_APP_KEY_BYTES)
        .map(|index| seed.wrapping_mul(31).wrapping_add((index * 17) as u8) ^ 0x5A)
        .collect();
    AppKey::from_bytes(&bytes).expect("valid test AppKey")
}

fn key_b64(seed: u8) -> String {
    let bytes: Vec<u8> = (0..MIN_APP_KEY_BYTES)
        .map(|index| seed.wrapping_mul(31).wrapping_add((index * 17) as u8) ^ 0x5A)
        .collect();
    STANDARD.encode(bytes)
}

#[test]
fn secret_round_trip_and_nonce_unpredictability() {
    let key = test_key(1);
    let first = encrypt_secret(&key, "sk_live_top_secret_value").expect("encrypt first");
    let second = encrypt_secret(&key, "sk_live_top_secret_value").expect("encrypt second");
    assert!(first.starts_with(SECRET_CIPHERTEXT_PREFIX));
    assert!(second.starts_with(SECRET_CIPHERTEXT_PREFIX));
    assert_ne!(first, second, "random 96-bit nonce must differ per call");
    assert_eq!(
        decrypt_secret(&key, &first).expect("decrypt first"),
        "sk_live_top_secret_value"
    );
    assert_eq!(
        decrypt_secret(&key, &second).expect("decrypt second"),
        "sk_live_top_secret_value"
    );
}

#[test]
fn wrong_key_wrong_aad_and_tampering_fail() {
    let key_a = test_key(2);
    let key_b = test_key(3);
    let ct = encrypt_secret_with_aad(&key_a, "api-secret", b"tenant:42:col:api_key")
        .expect("encrypt with aad");

    assert!(matches!(
        decrypt_secret_with_aad(&key_b, &ct, b"tenant:42:col:api_key"),
        Err(CryptoError::Invalid)
    ));
    assert!(matches!(
        decrypt_secret_with_aad(&key_a, &ct, b"tenant:99:col:api_key"),
        Err(CryptoError::Invalid)
    ));
    assert!(matches!(
        decrypt_secret(&key_a, &ct),
        Err(CryptoError::Invalid)
    ));

    let raw = URL_SAFE_NO_PAD
        .decode(ct.strip_prefix(SECRET_CIPHERTEXT_PREFIX).unwrap())
        .unwrap();
    for index in [0, raw.len() / 2, raw.len() - 1] {
        let mut flipped = raw.clone();
        flipped[index] ^= 0x01;
        let tampered = format!(
            "{SECRET_CIPHERTEXT_PREFIX}{}",
            URL_SAFE_NO_PAD.encode(flipped)
        );
        assert!(
            matches!(
                decrypt_secret_with_aad(&key_a, &tampered, b"tenant:42:col:api_key"),
                Err(CryptoError::Invalid)
            ),
            "bit flip at index {index} must fail authentication"
        );
    }
}

#[test]
fn malformed_inputs_and_domain_isolation_are_rejected() {
    let key = test_key(4);
    for bad in [
        "",
        "plaintext",
        "kxed:v2:AAAA",
        "kxed:v1:!!!not-base64!!!",
        "kxed:v1:AAAA",
    ] {
        assert!(
            matches!(decrypt_secret(&key, bad), Err(CryptoError::Malformed)),
            "malformed input `{bad}` must fail with Malformed"
        );
    }

    let crypto = Crypto::new(key.clone());
    let general_token = crypto
        .encrypt_string("kxed secret field v1", "hello")
        .expect("general encrypt");
    assert!(decrypt_secret(&key, &general_token).is_err());

    let secret_ct = encrypt_secret(&key, "hello").expect("secret encrypt");
    assert!(
        crypto
            .decrypt_string("kxed secret field v1", &secret_ct)
            .is_err()
    );
}

#[test]
fn app_ctx_secret_convenience_and_key_rotation() {
    let old_b64 = key_b64(10);
    let new_b64 = key_b64(11);

    let old_repo = ConfigLoader::testing()
        .with_override("app.key", &old_b64)
        .unwrap()
        .load()
        .unwrap();
    let old_ctx = ctx_from_repo(old_repo);
    let ct = old_ctx
        .encrypt_secret_with_aad("rotated-secret", b"webhook:1")
        .expect("old ctx encrypt");

    let rotated_repo = ConfigLoader::testing()
        .with_override("app.key", &new_b64)
        .unwrap()
        .with_override("app.previous_keys", &old_b64)
        .unwrap()
        .load()
        .unwrap();
    let rotated_ctx = ctx_from_repo(rotated_repo);
    assert_eq!(
        rotated_ctx
            .decrypt_secret_with_aad(&ct, b"webhook:1")
            .expect("rotated ctx decrypt"),
        "rotated-secret"
    );

    let fresh = rotated_ctx.encrypt_secret("fresh-secret").expect("fresh");
    assert_eq!(
        rotated_ctx.decrypt_secret(&fresh).expect("decrypt fresh"),
        "fresh-secret"
    );

    let missing_repo = ConfigLoader::testing().load().unwrap();
    let missing_ctx = ctx_from_repo(missing_repo);
    let err = missing_ctx.encrypt_secret("x").unwrap_err();
    assert_eq!(err.code(), Some("app_key_missing"));
}

#[test]
fn mask_secret_handles_boundaries_and_utf8() {
    assert_eq!(mask_secret(""), "");
    assert_eq!(mask_secret("   "), "");
    assert_eq!(mask_secret("a"), "***");
    assert_eq!(mask_secret("short123456"), "***");
    assert_eq!(mask_secret("123456789012"), "1234***9012");
    assert_eq!(mask_secret("  sk_live_1234567890abcdef  "), "sk_l***cdef");
    assert_eq!(
        mask_secret("密钥测试数据一二三四五六七"),
        "密钥测试***四五六七"
    );
}

#[test]
fn keyring_secret_rotation_once_guard_and_legacy_plaintext() {
    let old_key = test_key(20);
    let new_key = test_key(21);
    let unrelated_key = test_key(22);

    let old_ring = AppKeyRing::new(old_key.clone(), []);
    let rotated_ring = AppKeyRing::new(new_key, [old_key]);
    let other_ring = AppKeyRing::new(unrelated_key, []);

    let ct = old_ring.encrypt_secret("db-password").expect("encrypt");
    assert!(is_encrypted_secret(&ct));
    assert!(!is_encrypted_secret("db-password"));

    assert_eq!(
        rotated_ring.decrypt_secret(&ct).expect("rotated decrypt"),
        "db-password"
    );
    assert!(matches!(
        other_ring.decrypt_secret(&ct),
        Err(CryptoError::Invalid)
    ));

    let aad = b"table:providers:col:token";
    let ct_aad = old_ring
        .encrypt_secret_with_aad("api-token", aad)
        .expect("encrypt aad");
    assert_eq!(
        rotated_ring
            .decrypt_secret_with_aad(&ct_aad, aad)
            .expect("rotated decrypt aad"),
        "api-token"
    );
    assert!(matches!(
        rotated_ring.decrypt_secret_with_aad(&ct_aad, b"wrong-aad"),
        Err(CryptoError::Invalid)
    ));

    let once_ct = rotated_ring
        .encrypt_secret_once("fresh-token")
        .expect("encrypt once");
    assert!(matches!(
        rotated_ring.encrypt_secret_once(&once_ct),
        Err(CryptoError::Encode(_))
    ));
    assert!(matches!(
        rotated_ring.encrypt_secret_once_with_aad(&ct_aad, aad),
        Err(CryptoError::Encode(_))
    ));

    assert_eq!(
        rotated_ring
            .decrypt_secret_or_plaintext("legacy-plain-value")
            .expect("legacy plaintext passthrough"),
        "legacy-plain-value"
    );
    assert_eq!(
        rotated_ring
            .decrypt_secret_or_plaintext(&ct)
            .expect("legacy helper decrypts ciphertext"),
        "db-password"
    );
    assert_eq!(
        rotated_ring
            .decrypt_secret_or_plaintext_with_aad(&ct_aad, aad)
            .expect("legacy helper decrypts aad ciphertext"),
        "api-token"
    );
    assert!(matches!(
        rotated_ring.decrypt_secret_or_plaintext("kxed:v1:corrupted!!!"),
        Err(CryptoError::Malformed)
    ));
}

proptest! {
    #[test]
    fn prop_secret_round_trip_and_aad_binding(
        plaintext in "\\PC{0,512}",
        aad in proptest::collection::vec(any::<u8>(), 0..64),
        other_aad in proptest::collection::vec(any::<u8>(), 0..64),
    ) {
        let key = test_key(7);
        let ct = encrypt_secret_with_aad(&key, &plaintext, &aad).unwrap();
        prop_assert!(ct.starts_with(SECRET_CIPHERTEXT_PREFIX));
        let decrypted = decrypt_secret_with_aad(&key, &ct, &aad).unwrap();
        prop_assert_eq!(decrypted, plaintext);
        if other_aad != aad {
            prop_assert!(matches!(
                decrypt_secret_with_aad(&key, &ct, &other_aad),
                Err(CryptoError::Invalid)
            ));
        }
    }

    #[test]
    fn prop_mask_secret_never_panics_and_hides_middle(input in "\\PC{0,128}") {
        let masked = mask_secret(&input);
        let trimmed = input.trim();
        let char_count = trimmed.chars().count();
        if char_count == 0 {
            prop_assert_eq!(masked, "");
        } else if char_count < 12 {
            prop_assert_eq!(masked, "***");
        } else {
            prop_assert!(masked.contains("***"));
            prop_assert_eq!(masked.chars().count(), 11);
        }
    }
}
