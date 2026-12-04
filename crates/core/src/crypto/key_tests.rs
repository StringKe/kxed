//! 属性测试：覆盖主密钥弱密钥拦截、错误脱敏与 `previous_keys` 旧密钥零停机轮换（对应 fix 6422ab1d4）。

use super::{AppConfig, AppKey, Crypto, MIN_APP_KEY_BYTES};
use crate::ctx::AppCtxCrypto;
use crate::plugin::AppState;
use crate::{AppCtx, ConfigLoader, ConfigRepository};
use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use proptest::prelude::*;

fn context(repository: ConfigRepository) -> AppCtx {
    let state = AppState::default();
    state.insert("test", repository).unwrap();
    AppCtx::new(state)
}

fn strong_key_bytes() -> impl Strategy<Value = Vec<u8>> {
    prop::collection::vec(any::<u8>(), MIN_APP_KEY_BYTES..=96)
        .prop_filter("strong key must not be weak", |bytes| {
            !super::is_weak_key_bytes(bytes)
        })
}

fn weak_repeated_key_bytes() -> impl Strategy<Value = Vec<u8>> {
    (any::<u8>(), MIN_APP_KEY_BYTES..=96).prop_map(|(byte, len)| vec![byte; len])
}

fn with_optional_prefix_and_wrapping(b64: &str, use_prefix: bool, wrap_at: usize) -> String {
    let mut out = String::new();
    if use_prefix {
        out.push_str("base64:");
    }
    if wrap_at == 0 || wrap_at >= b64.len() {
        out.push_str(b64);
    } else {
        for chunk in b64.as_bytes().chunks(wrap_at) {
            out.push_str(std::str::from_utf8(chunk).expect("base64 is ascii"));
            out.push('\n');
        }
    }
    out
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(128))]

    #[test]
    fn repeated_byte_keys_rejected_as_primary_and_redacted_but_accepted_as_previous(
        raw in weak_repeated_key_bytes(),
        use_prefix in any::<bool>(),
        wrap_at in prop::sample::select(vec![0usize, 16, 64, 76]),
    ) {
        let b64 = STANDARD.encode(&raw);
        let formatted = with_optional_prefix_and_wrapping(&b64, use_prefix, wrap_at);

        let err = AppKey::from_base64(&formatted)
            .expect_err("repeated-byte key must be rejected as primary app.key");
        let rendered = err.to_string();
        prop_assert!(!rendered.contains(&b64));
        prop_assert!(!rendered.contains(&formatted));

        let (prev_key, weak) = AppKey::from_base64_previous(&formatted)
            .expect("legacy repeated-byte key must be accepted in previous_keys");
        prop_assert!(weak);
        let ct = Crypto::new(prev_key).encrypt_string("k", "ok").unwrap();
        prop_assert_eq!(
            Crypto::new(AppKey::from_bytes(&raw).unwrap())
                .decrypt_string("k", &ct)
                .unwrap(),
            "ok"
        );
    }

    #[test]
    fn short_keys_always_rejected_in_both_primary_and_previous(
        raw in prop::collection::vec(any::<u8>(), 0..MIN_APP_KEY_BYTES),
    ) {
        let b64 = STANDARD.encode(&raw);
        prop_assert!(AppKey::from_base64(&b64).is_err());
        prop_assert!(AppKey::from_base64_previous(&b64).is_err());
    }

    #[test]
    fn strong_keys_accepted_with_weak_flag_false(
        raw in strong_key_bytes(),
        use_prefix in any::<bool>(),
    ) {
        let b64 = STANDARD.encode(&raw);
        let formatted = with_optional_prefix_and_wrapping(&b64, use_prefix, 64);

        let primary = AppKey::from_base64(&formatted).expect("strong key must parse");
        let (previous, weak) = AppKey::from_base64_previous(&formatted)
            .expect("strong key must parse as previous key");
        prop_assert!(!weak);
        let ct = Crypto::new(primary).encrypt_string("k", "ok").unwrap();
        prop_assert_eq!(Crypto::new(previous).decrypt_string("k", &ct).unwrap(), "ok");
    }

    #[test]
    fn legacy_weak_previous_key_rotates_cleanly_for_arbitrary_plaintext_and_aad(
        legacy_raw in weak_repeated_key_bytes(),
        primary_raw in strong_key_bytes(),
        purpose in "[a-z][a-z0-9_.]{0,24}",
        plaintext in ".*",
    ) {
        let legacy_b64 = STANDARD.encode(&legacy_raw);
        let primary_b64 = STANDARD.encode(&primary_raw);

        // 弱密钥不能作为主密钥加载。
        let bad_repo = ConfigLoader::testing()
            .with_override("app.key", legacy_b64.as_str())
            .unwrap()
            .load()
            .unwrap();
        let err = bad_repo.config::<AppConfig>().err().expect("weak primary must fail");
        prop_assert!(!err.to_string().contains(&legacy_b64));

        // 旧密钥加密的密文在轮换后可解密、标记需重加密，重加密后不再标记且解密一致。
        let legacy_crypto = Crypto::new(AppKey::from_bytes(&legacy_raw).unwrap());
        let old_ct = legacy_crypto.encrypt_string(&purpose, &plaintext).unwrap();

        let rotated = ConfigLoader::testing()
            .with_override("app.key", primary_b64.as_str())
            .unwrap()
            .with_override("app.previous_keys", vec![legacy_b64])
            .unwrap()
            .load()
            .unwrap();
        let ctx = context(rotated);
        let crypto = ctx.crypto().unwrap();

        prop_assert!(crypto.needs_reencrypt(&old_ct));
        prop_assert_eq!(crypto.decrypt_string(&purpose, &old_ct).unwrap(), plaintext.clone());

        let fresh_ct = crypto.encrypt_string(&purpose, &plaintext).unwrap();
        prop_assert!(!crypto.needs_reencrypt(&fresh_ct));
        prop_assert_eq!(crypto.decrypt_string(&purpose, &fresh_ct).unwrap(), plaintext);
    }
}
