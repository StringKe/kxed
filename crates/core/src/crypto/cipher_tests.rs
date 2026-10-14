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

#[test]
fn crypto_round_trips_bytes_strings_and_json() {
    let crypto = Crypto::new(key(1));
    let token = crypto.encrypt(b"secret bytes").unwrap();
    assert_eq!(crypto.decrypt(&token).unwrap(), b"secret bytes");
    assert!(!token.contains("secret"));
    assert_ne!(token, crypto.encrypt(b"secret bytes").unwrap());

    let text = crypto.encrypt_string("hello").unwrap();
    assert_eq!(crypto.decrypt_string(&text).unwrap(), "hello");

    let invite = Invite {
        team: 7,
        email: "a@example.com".into(),
    };
    let sealed = crypto.encrypt_json(&invite).unwrap();
    assert_eq!(crypto.decrypt_json::<Invite>(&sealed).unwrap(), invite);
    assert!(matches!(
        crypto.decrypt_json::<Vec<u8>>(&sealed),
        Err(CryptoError::Decode(_))
    ));
}

#[test]
fn tampered_or_foreign_ciphertexts_are_rejected_without_panicking() {
    let crypto = Crypto::new(key(1));
    let token = crypto.encrypt(b"payload").unwrap();
    let mut bytes = URL_SAFE_NO_PAD.decode(&token).unwrap();
    let last = bytes.len() - 1;
    bytes[last] ^= 1;
    let tampered = URL_SAFE_NO_PAD.encode(&bytes);
    assert!(matches!(
        crypto.decrypt(&tampered),
        Err(CryptoError::Invalid)
    ));

    let other = Crypto::new(key(2));
    assert!(matches!(other.decrypt(&token), Err(CryptoError::Invalid)));
    for malformed in ["", "!!", "AQ", &token[..10]] {
        assert!(
            matches!(crypto.decrypt(malformed), Err(CryptoError::Malformed)),
            "{malformed}"
        );
    }
    let mut wrong_version = URL_SAFE_NO_PAD.decode(&token).unwrap();
    wrong_version[0] = 9;
    assert!(matches!(
        crypto.decrypt(&URL_SAFE_NO_PAD.encode(wrong_version)),
        Err(CryptoError::Malformed)
    ));
}

#[test]
fn rotation_keeps_old_ciphertexts_readable_and_encrypts_with_the_current_key() {
    let old = Crypto::new(key(1));
    let before = old.encrypt(b"issued before rotation").unwrap();
    let rotated = Crypto::new(key(2)).with_previous(key(1));
    assert_eq!(rotated.decrypt(&before).unwrap(), b"issued before rotation");
    let after = rotated.encrypt(b"issued after rotation").unwrap();
    assert!(matches!(old.decrypt(&after), Err(CryptoError::Invalid)));
    assert_eq!(
        Crypto::new(key(2)).decrypt(&after).unwrap(),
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
    assert!(matches!(crypto.decrypt(&sealed), Err(CryptoError::Invalid)));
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
    let encoded = base64::engine::general_purpose::STANDARD.encode([3; 64]);
    assert!(AppKey::from_base64(&encoded).is_ok());
    assert!(AppKey::from_base64(&format!("base64:{encoded}")).is_ok());
    let wrapped = format!("{}\n{}\n", &encoded[..64], &encoded[64..]);
    assert!(AppKey::from_base64(&wrapped).is_ok());
    assert_eq!(
        format!("{:?}", AppKey::from_base64(&encoded).unwrap()),
        "AppKey([redacted])"
    );
}
