use super::*;
use crate::plugin::AppState;
use crate::{ConfigError, ConfigLoader, ConfigRepository, StatusCode};
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use std::fs;

fn raw_key(byte: u8) -> [u8; MIN_APP_KEY_BYTES] {
    std::array::from_fn(|i| byte.wrapping_add((i as u8).wrapping_mul(37)) ^ (i as u8))
}

fn encoded(byte: u8) -> String {
    STANDARD.encode(raw_key(byte))
}

fn context(repository: ConfigRepository) -> AppCtx {
    let state = AppState::default();
    state.insert("test", repository).unwrap();
    AppCtx::new(state)
}

fn configured(key: &str) -> AppCtx {
    context(
        ConfigLoader::testing()
            .with_override("app.key", key)
            .unwrap()
            .load()
            .unwrap(),
    )
}

#[test]
fn crypto_and_signer_read_app_key_from_config() {
    let ctx = configured(&encoded(1));
    let token = ctx
        .crypto()
        .unwrap()
        .encrypt_string("test", "payload")
        .unwrap();
    let direct = Crypto::new(AppKey::from_bytes(&raw_key(1)).unwrap());
    assert_eq!(direct.decrypt_string("test", &token).unwrap(), "payload");
    let url = ctx.signer().unwrap().sign_url("/a", None).unwrap();
    assert!(url.starts_with("/a?signature="), "{url}");
}

#[test]
fn crypto_without_app_key_fails_closed() {
    let ctx = context(ConfigLoader::testing().load().unwrap());
    for error in [ctx.crypto().unwrap_err(), ctx.signer().unwrap_err()] {
        assert_eq!(error.status(), StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(error.code(), Some("app_key_missing"));
        assert_eq!(
            (
                crate::CallFailure::class(&error),
                crate::CallFailure::may_have_executed(&error)
            ),
            (crate::FailureClass::Settled, false)
        );
    }
    assert!(configured("").crypto().is_err());
    let detached = AppCtx::new(AppState::default());
    assert_eq!(
        detached.crypto().unwrap_err().status(),
        StatusCode::INTERNAL_SERVER_ERROR
    );
}

#[test]
fn short_or_undecodable_keys_are_rejected_without_echoing_them() {
    let short = STANDARD.encode(b"too-short-secret-material");
    for value in [short.as_str(), "not-base64-secret!!"] {
        let repository = ConfigLoader::testing()
            .with_override("app.key", value)
            .unwrap()
            .load()
            .unwrap();
        let error = repository
            .config::<AppConfig>()
            .err()
            .expect("short key must fail");
        let message = error.to_string();
        assert!(!message.contains(value), "{message}");
        assert!(message.contains("64 bytes"), "{message}");
    }
    let previous = ConfigLoader::testing()
        .with_override("app.key", encoded(1))
        .unwrap()
        .with_override("app.previous_keys", vec![short.clone()])
        .unwrap()
        .load()
        .unwrap();
    let message = previous
        .config::<AppConfig>()
        .err()
        .expect("short previous key")
        .to_string();
    assert!(!message.contains(&short), "{message}");
}

#[test]
fn previous_keys_without_a_current_key_and_bad_urls_are_rejected() {
    let orphan = ConfigLoader::testing()
        .with_override("app.previous_keys", vec![encoded(1)])
        .unwrap()
        .load()
        .unwrap();
    assert!(matches!(
        orphan.config::<AppConfig>(),
        Err(ConfigError::Section { .. })
    ));
    for url in [
        "ftp://app.example.com",
        "https://",
        "https://a.example.com/?x=1",
        "app.example.com",
    ] {
        let repository = ConfigLoader::testing()
            .with_override("app.url", url)
            .unwrap()
            .load()
            .unwrap();
        assert!(repository.config::<AppConfig>().is_err(), "{url}");
    }
    let repository = ConfigLoader::testing()
        .with_override("app.url", "https://app.example.com/base/")
        .unwrap()
        .load()
        .unwrap();
    assert_eq!(
        repository.config::<AppConfig>().unwrap().url(),
        Some("https://app.example.com/base")
    );
}

#[test]
fn environment_keys_override_config_files_and_previous_keys_take_a_comma_list() {
    let root = tempfile::tempdir().unwrap();
    fs::create_dir(root.path().join("config")).unwrap();
    fs::write(
        root.path().join("config/app.toml"),
        format!("key = \"{}\"\n", encoded(1)),
    )
    .unwrap();
    fs::write(
        root.path().join(".env"),
        format!(
            "KXED__APP__KEY={}\nKXED__APP__PREVIOUS_KEYS={},{}\n",
            encoded(2),
            encoded(1),
            encoded(3)
        ),
    )
    .unwrap();
    let repository = ConfigLoader::testing()
        .root(root.path())
        .read_files(true)
        .read_dotenv(true)
        .load()
        .unwrap();
    let ctx = context(repository);
    let token = ctx.crypto().unwrap().encrypt("test", b"x").unwrap();
    let current = Crypto::new(AppKey::from_bytes(&raw_key(2)).unwrap());
    assert_eq!(current.decrypt("test", &token).unwrap(), b"x");
    for previous in [1, 3] {
        let old = Signer::new(AppKey::from_bytes(&raw_key(previous)).unwrap());
        let issued = old
            .sign_token("p", &previous, std::time::Duration::from_secs(60))
            .unwrap();
        assert_eq!(
            ctx.signer()
                .unwrap()
                .verify_token::<u8>("p", &issued)
                .unwrap(),
            previous
        );
    }
}

#[test]
fn derived_subkeys_depend_on_the_key_and_the_purpose_and_follow_rotation_order() {
    let derive = |byte: u8, purpose: &str| {
        let mut out = [0u8; 64];
        AppKey::from_bytes(&raw_key(byte))
            .unwrap()
            .derive(purpose, &mut out);
        out
    };
    assert_eq!(derive(1, "session cookie"), derive(1, "session cookie"));
    assert_ne!(derive(1, "session cookie"), derive(1, "fly totp"));
    assert_ne!(derive(1, "session cookie"), derive(2, "session cookie"));
    let repository = ConfigLoader::testing()
        .with_override("app.key", encoded(2))
        .unwrap()
        .with_override("app.previous_keys", vec![encoded(1)])
        .unwrap()
        .load()
        .unwrap();
    let config = repository.config::<AppConfig>().unwrap();
    let derived: Vec<_> = config
        .keys()
        .map(|key| {
            let mut out = [0u8; 64];
            key.derive("session cookie", &mut out);
            out
        })
        .collect();
    assert_eq!(
        derived,
        [derive(2, "session cookie"), derive(1, "session cookie")]
    );
    let empty = ConfigLoader::testing().load().unwrap();
    assert_eq!(empty.config::<AppConfig>().unwrap().keys().count(), 0);
}

#[test]
fn legacy_weak_previous_key_allows_rotation_while_weak_primary_key_is_rejected() {
    let legacy_raw = [0x42u8; MIN_APP_KEY_BYTES];
    let legacy_b64 = STANDARD.encode(legacy_raw);

    // 弱密钥直接设为 app.key 仍严格拒绝且不回显输入。
    let rejected = ConfigLoader::testing()
        .with_override("app.key", legacy_b64.as_str())
        .unwrap()
        .load()
        .unwrap();
    let error = rejected
        .config::<AppConfig>()
        .err()
        .expect("weak primary app.key must be rejected")
        .to_string();
    assert!(!error.contains(&legacy_b64), "{error}");

    // 强主密钥 + 旧版重复字节密钥放进 app.previous_keys 可通过配置校验并零停机解密重加密。
    let legacy_crypto = Crypto::new(AppKey::from_bytes(&legacy_raw).unwrap());
    let legacy_ciphertext = legacy_crypto
        .encrypt_string("users.phone", "13800138000")
        .unwrap();

    let rotated = ConfigLoader::testing()
        .with_override("app.key", encoded(9))
        .unwrap()
        .with_override("app.previous_keys", vec![legacy_b64])
        .unwrap()
        .load()
        .unwrap();
    let ctx = context(rotated);
    let crypto = ctx.crypto().unwrap();
    assert!(crypto.needs_reencrypt(&legacy_ciphertext));
    assert_eq!(
        crypto
            .decrypt_string("users.phone", &legacy_ciphertext)
            .unwrap(),
        "13800138000"
    );
    let fresh = crypto.encrypt_string("users.phone", "13800138000").unwrap();
    assert!(!crypto.needs_reencrypt(&fresh));
}

#[test]
fn app_keys_are_registered_as_cluster_consistent_secrets() {
    let check = crate::section_checks()
        .into_iter()
        .find(|check| check.namespace == "app")
        .unwrap();
    assert_eq!(check.secret_keys, ["key", "previous_keys"]);
    assert_eq!(
        check.cluster_consistent,
        ["key", "previous_keys", "url", "name", "slug"]
    );
    assert!(check.owners.is_empty());
}
