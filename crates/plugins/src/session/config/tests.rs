use crate::session::SessionConfig;
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use kxed_core::ConfigLoader;

fn section_with_key(mode: &str, key: &str) -> Result<(), String> {
    ConfigLoader::testing()
        .with_override("session.cookie.protection.mode", mode)
        .and_then(|loader| loader.with_override("session.cookie.protection.key", key))
        .and_then(|loader| loader.load())
        .and_then(|repository| repository.config::<SessionConfig>().map(drop))
        .map_err(|error| error.to_string())
}

/// 预检只读 section 不装 cookie layer：密钥解码与长度必须在 section 校验里判定，预检才与启动同一结论。
#[test]
fn a_short_or_undecodable_cookie_key_fails_the_section() {
    let short = STANDARD.encode([7_u8; 48]);
    let not_base64 = "not-base64-super-secret";
    for (mode, key) in [("signed", short.as_str()), ("private", not_base64)] {
        let message = section_with_key(mode, key).expect_err("weak key must fail");
        assert!(
            message.contains("valid base64 for at least 64 bytes"),
            "{message}"
        );
        assert!(!message.contains(key), "{message}");
    }
    let valid = STANDARD.encode(std::array::from_fn::<u8, 64, _>(|i| {
        7_u8.wrapping_add((i as u8).wrapping_mul(37)) ^ (i as u8)
    }));
    section_with_key("signed", &valid).expect("a 64-byte key is accepted");
}

#[test]
fn partitioned_cookie_requires_same_site_none_and_secure() {
    let defaults = ConfigLoader::testing()
        .load()
        .unwrap()
        .config::<SessionConfig>()
        .unwrap();
    assert!(!defaults.cookie.partitioned);

    for (same_site, secure) in [
        ("strict", true),
        ("lax", true),
        ("none", false),
        ("lax", false),
    ] {
        let error = ConfigLoader::testing()
            .with_override("session.cookie.partitioned", true)
            .unwrap()
            .with_override("session.cookie.same_site", same_site)
            .unwrap()
            .with_override("session.cookie.secure", secure)
            .unwrap()
            .load()
            .unwrap()
            .config::<SessionConfig>()
            .err()
            .unwrap_or_else(|| {
                panic!("partitioned=true with same_site={same_site} secure={secure} must fail")
            })
            .to_string();
        assert!(error.contains("partitioned"), "{error}");
    }

    let valid = ConfigLoader::testing()
        .with_override("session.cookie.partitioned", true)
        .unwrap()
        .with_override("session.cookie.same_site", "none")
        .unwrap()
        .with_override("session.cookie.secure", true)
        .unwrap()
        .load()
        .unwrap()
        .config::<SessionConfig>()
        .expect("SameSite=None and Secure=true accepts partitioned");
    assert!(valid.cookie.partitioned);
}
