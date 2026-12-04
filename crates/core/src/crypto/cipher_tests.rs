use super::*;
use crate::{CallFailure, FailureClass, StatusCode};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;

fn key(byte: u8) -> AppKey {
    AppKey::from_bytes(&[byte; MIN_APP_KEY_BYTES]).unwrap()
}

#[derive(Debug, PartialEq, serde::Serialize, serde::Deserialize)]
struct Invite {
    team: u64,
    email: String,
}

const PURPOSE: &str = "test payload";

#[test]
fn crypto_round_trips_bytes_strings_and_json() {
    let crypto = Crypto::new(key(1));
    let token = crypto.encrypt(PURPOSE, b"secret bytes").unwrap();
    assert_eq!(crypto.decrypt(PURPOSE, &token).unwrap(), b"secret bytes");
    assert!(!token.contains("secret"));
    assert_ne!(token, crypto.encrypt(PURPOSE, b"secret bytes").unwrap());

    let text = crypto.encrypt_string(PURPOSE, "hello").unwrap();
    assert_eq!(crypto.decrypt_string(PURPOSE, &text).unwrap(), "hello");

    let invite = Invite {
        team: 7,
        email: "a@example.com".into(),
    };
    let sealed = crypto.encrypt_json("invite", &invite).unwrap();
    assert_eq!(
        crypto.decrypt_json::<Invite>("invite", &sealed).unwrap(),
        invite
    );
    assert!(matches!(
        crypto.decrypt_json::<Vec<u8>>("invite", &sealed),
        Err(CryptoError::Decode(_))
    ));
}

/// 同一把 key、形状兼容的载荷：邀请的密文贴到重置密码处、A 列的密文贴到 B 列都解不开，与被篡改同一个错误。
#[test]
fn a_ciphertext_does_not_open_under_another_purpose() {
    let crypto = Crypto::new(key(1));
    let invite = Invite {
        team: 7,
        email: "a@example.com".into(),
    };
    let sealed = crypto.encrypt_json("invite", &invite).unwrap();
    assert!(matches!(
        crypto.decrypt_json::<Invite>("password reset", &sealed),
        Err(CryptoError::Invalid)
    ));
    let column = crypto.encrypt_string("users.phone", "555-0100").unwrap();
    for other in ["users.email", "", "users.phone "] {
        assert!(
            matches!(
                crypto.decrypt_string(other, &column),
                Err(CryptoError::Invalid)
            ),
            "{other:?}"
        );
    }
    assert_eq!(
        crypto.decrypt_string("users.phone", &column).unwrap(),
        "555-0100"
    );
}

/// 用途与 private cookie 名写成同一个词，两边的密文也不互通。
#[test]
fn a_purpose_and_a_private_cookie_name_never_share_a_context() {
    let crypto = Crypto::new(key(1));
    let sealed = crypto.encrypt(PURPOSE, b"value").unwrap();
    let cookie_context: &[u8] = b"kxed private cookie v2:";
    assert!(matches!(
        crypto.open(&sealed, &[cookie_context, PURPOSE.as_bytes()].concat()),
        Err(CryptoError::Invalid)
    ));
    assert!(matches!(
        crypto.open(&sealed, b""),
        Err(CryptoError::Invalid)
    ));
}

#[test]
fn tampered_or_foreign_ciphertexts_are_rejected_without_panicking() {
    let crypto = Crypto::new(key(1));
    let token = crypto.encrypt(PURPOSE, b"payload").unwrap();
    let mut bytes = URL_SAFE_NO_PAD.decode(&token).unwrap();
    let last = bytes.len() - 1;
    bytes[last] ^= 1;
    let tampered = URL_SAFE_NO_PAD.encode(&bytes);
    assert!(matches!(
        crypto.decrypt(PURPOSE, &tampered),
        Err(CryptoError::Invalid)
    ));

    let other = Crypto::new(key(2));
    assert!(matches!(
        other.decrypt(PURPOSE, &token),
        Err(CryptoError::Invalid)
    ));
    for malformed in ["", "!!", "AQ", &token[..10]] {
        assert!(
            matches!(
                crypto.decrypt(PURPOSE, malformed),
                Err(CryptoError::Malformed)
            ),
            "{malformed}"
        );
    }
    let mut wrong_version = URL_SAFE_NO_PAD.decode(&token).unwrap();
    wrong_version[0] = 9;
    assert!(matches!(
        crypto.decrypt(PURPOSE, &URL_SAFE_NO_PAD.encode(wrong_version)),
        Err(CryptoError::Malformed)
    ));
}

/// 上限按 base64 串长计：解密在解码前拒绝超长输入，加密拒绝产出超长密文，上限以内的最长密文照常往返。
#[test]
fn ciphertexts_longer_than_the_limit_are_refused_both_ways() {
    use super::cipher::{MAX_CIPHERTEXT_BYTES, SEALED_OVERHEAD};
    let crypto = Crypto::new(key(1));
    let longest = MAX_CIPHERTEXT_BYTES / 4 * 3 - SEALED_OVERHEAD;
    let token = crypto.encrypt(PURPOSE, &vec![7; longest]).unwrap();
    assert_eq!(token.len(), MAX_CIPHERTEXT_BYTES);
    assert_eq!(crypto.decrypt(PURPOSE, &token).unwrap().len(), longest);
    assert!(matches!(
        crypto.encrypt(PURPOSE, &vec![7; longest + 1]),
        Err(CryptoError::Encode(_))
    ));
    let padded = format!("{token}A");
    assert!(matches!(
        crypto.decrypt(PURPOSE, &padded),
        Err(CryptoError::Malformed)
    ));
    assert_eq!(
        AppErr::from(CryptoError::Malformed).code(),
        Some("decrypt_failed")
    );
}

#[test]
fn rotation_keeps_old_ciphertexts_readable_and_encrypts_with_the_current_key() {
    let old = Crypto::new(key(1));
    let before = old.encrypt(PURPOSE, b"issued before rotation").unwrap();
    let rotated = Crypto::new(key(2)).with_previous(key(1));
    assert_eq!(
        rotated.decrypt(PURPOSE, &before).unwrap(),
        b"issued before rotation"
    );
    let after = rotated.encrypt(PURPOSE, b"issued after rotation").unwrap();
    assert!(matches!(
        old.decrypt(PURPOSE, &after),
        Err(CryptoError::Invalid)
    ));
    assert_eq!(
        Crypto::new(key(2)).decrypt(PURPOSE, &after).unwrap(),
        b"issued after rotation"
    );
}

#[test]
fn a_context_bound_ciphertext_opens_only_under_the_same_context() {
    let crypto = Crypto::new(key(1));
    let sealed = crypto.seal(b"cart-7", b"cookie:cart").unwrap();
    assert_eq!(crypto.open(&sealed, b"cookie:cart").unwrap(), b"cart-7");
    assert!(matches!(
        crypto.open(&sealed, b"cookie:theme"),
        Err(CryptoError::Invalid)
    ));
    assert!(matches!(
        crypto.decrypt("cookie:cart", &sealed),
        Err(CryptoError::Invalid)
    ));
}

#[test]
fn decrypt_failures_are_bad_requests_and_encrypt_failures_are_server_side() {
    let rejected = AppErr::from(CryptoError::Invalid);
    assert_eq!(rejected.status(), StatusCode::BAD_REQUEST);
    assert_eq!(rejected.code(), Some("decrypt_failed"));
    assert_eq!(rejected.class(), FailureClass::Settled);
    let internal = AppErr::from(CryptoError::Encode("secret".into()));
    assert_eq!(internal.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(internal.code(), Some("encrypt_failed"));
    assert!(!internal.to_string().contains("secret"));
    let random = AppErr::from(CryptoError::Random);
    assert_eq!(random.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(random.code(), Some("random_unavailable"));
    assert_eq!(random.class(), FailureClass::NotExecuted);
}

#[test]
fn keys_shorter_than_64_bytes_are_rejected_and_never_printed() {
    assert_eq!(AppKey::from_bytes(&[1; 63]).unwrap_err(), AppKeyError);
    assert!(AppKey::from_base64("c2hvcnQ=").is_err());
    assert!(AppKey::from_base64("not base64 at all").is_err());
    let weak = base64::engine::general_purpose::STANDARD.encode([3; 64]);
    assert!(AppKey::from_base64(&weak).is_err());
    let placeholder = base64::engine::general_purpose::STANDARD
        .encode("changeme-placeholder-key-for-testing-that-is-over-64-bytes-long!!");
    assert!(AppKey::from_base64(&placeholder).is_err());
    let material: [u8; 64] = std::array::from_fn(|i| ((i * 37 + 11) ^ (i * 13)) as u8);
    let encoded = base64::engine::general_purpose::STANDARD.encode(material);
    assert!(AppKey::from_base64(&encoded).is_ok());
    assert!(AppKey::from_base64(&format!("base64:{encoded}")).is_ok());
    let wrapped = format!("{}\n{}\n", &encoded[..64], &encoded[64..]);
    assert!(AppKey::from_base64(&wrapped).is_ok());
    assert_eq!(
        format!("{:?}", AppKey::from_base64(&encoded).unwrap()),
        "AppKey([redacted])"
    );
    assert!(AppKeyError.to_string().contains("setup --keygen"));
}

#[test]
fn needs_reencrypt_flags_previous_key_and_non_current_version_and_ignores_current_or_malformed() {
    use super::cipher::MAX_CIPHERTEXT_BYTES;
    let old = Crypto::new(key(1));
    let before = old.encrypt(PURPOSE, b"issued before rotation").unwrap();
    let rotated = Crypto::new(key(2)).with_previous(key(1));

    assert!(rotated.needs_reencrypt(&before));
    let plaintext = rotated.decrypt(PURPOSE, &before).unwrap();
    let migrated = rotated.encrypt(PURPOSE, &plaintext).unwrap();
    assert!(!rotated.needs_reencrypt(&migrated));
    assert!(!old.needs_reencrypt(&before));

    let mut wrong_version = URL_SAFE_NO_PAD.decode(&migrated).unwrap();
    wrong_version[0] = 2;
    let other_version = URL_SAFE_NO_PAD.encode(wrong_version);
    assert!(rotated.needs_reencrypt(&other_version));

    let oversized = "A".repeat(MAX_CIPHERTEXT_BYTES + 1);
    for malformed in ["", "!!", "AQ", &migrated[..10], &oversized] {
        assert!(!rotated.needs_reencrypt(malformed), "{malformed}");
    }
}

#[test]
fn app_key_implements_zeroize_on_drop() {
    fn assert_zeroize_on_drop<T: secrecy::zeroize::ZeroizeOnDrop>() {}
    assert_zeroize_on_drop::<AppKey>();
}
