mod edge_cases;
mod governance;
mod http;
mod immutability;
mod sparkle;
#[cfg(all(feature = "delivery-sql", feature = "seaorm-sqlite"))]
mod sql;

use super::{
    DeliveryConfig, DeliveryPlugin, DeliverySigningKey, sha256_hex, validate_app_id,
    validate_asset_file_name, validate_channel, validate_entry_path, validate_pack_id,
    validate_permission, validate_platform_target, verify_ed25519_signature,
};
use kxed_core::plugin::Plugin;
use kxed_core::{ConfigLoader, ConfigRepository, ConfigSection};

#[test]
fn ed25519_signing_key_round_trips_and_rejects_tampering() {
    let key = DeliverySigningKey::generate().unwrap();
    let pub_b64 = key.public_key_base64();
    let payload = br#"{"version":"1.2.0","build":12}"#;
    let sig = key.sign_base64(payload);

    verify_ed25519_signature(&pub_b64, payload, &sig).unwrap();
    assert!(verify_ed25519_signature(&pub_b64, b"tampered", &sig).is_err());

    let seed_key = DeliverySigningKey::from_seed(&[7u8; 32]).unwrap();
    let sig2 = seed_key.sign_base64(payload);
    verify_ed25519_signature(&seed_key.public_key_base64(), payload, &sig2).unwrap();

    // 无效 base64 / 错误长度拒绝
    assert!(verify_ed25519_signature("not-base64!", payload, &sig).is_err());
    assert!(verify_ed25519_signature(&pub_b64, payload, "AAAA").is_err());
}

#[test]
fn validation_guards_enforce_open_targets_and_safe_paths() {
    validate_app_id("com.example.app").unwrap();
    validate_channel("stable").unwrap();
    validate_pack_id("mini-game_1").unwrap();
    validate_asset_file_name("bundle-12.kxpkg.zip").unwrap();

    for target in [
        "macos-aarch64",
        "macos-x86_64",
        "windows-x86_64",
        "linux-x86_64",
        "linux-aarch64",
        "ios",
        "android",
        "web",
    ] {
        validate_platform_target(target).unwrap();
    }
    assert!(validate_platform_target("MacOS").is_err());
    assert!(validate_platform_target("ios/arm64").is_err());
    assert!(validate_platform_target("").is_err());
    assert!(validate_platform_target("-bad").is_err());

    validate_entry_path("index.html").unwrap();
    validate_entry_path("sub/app/index.html").unwrap();
    assert!(validate_entry_path("/index.html").is_err());
    assert!(validate_entry_path("../secret.html").is_err());
    assert!(validate_entry_path("https://evil.test/x.html").is_err());
    assert!(validate_entry_path("index.html?x=1").is_err());

    validate_permission("auth.profile_readonly").unwrap();
    validate_permission("storage.scoped").unwrap();
    assert!(validate_permission("bad permission").is_err());
    assert!(validate_permission("").is_err());
    assert_eq!(sha256_hex(b"").len(), 64);
}

#[test]
fn delivery_config_and_plugin_routes_validate() {
    let repo: ConfigRepository = ConfigLoader::testing()
        .with_override("delivery.prefix", "/_updates")
        .unwrap()
        .with_override("delivery.public_base_url", "https://updates.example.com")
        .unwrap()
        .load()
        .unwrap();
    let cfg = repo.config::<DeliveryConfig>().unwrap();
    cfg.validate().unwrap();
    assert_eq!(cfg.prefix, "/_updates");

    let plugin = DeliveryPlugin::new();
    let routes = plugin.routes(&repo).unwrap();
    assert!(
        routes
            .iter()
            .any(|r| r.path == "/_updates/updates/{app_id}/{channel}/{file}")
    );
    assert!(
        routes
            .iter()
            .any(|r| r.path == "/_updates/updates/{app_id}/{channel}/packs/{pack_id}/{file}")
    );
    assert!(
        routes
            .iter()
            .any(|r| r.path == "/_updates/revocations/{app_id}/{file}")
    );
}
