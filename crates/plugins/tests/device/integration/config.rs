//! `device.*` 缺省值、来源优先级、脱敏与 fail-closed 预检一致性。

use kxed_core::plugin::{Plugin, ProcessLocalProbe};
use kxed_core::testing::PluginHarness;
use kxed_core::ConfigLoader;
use kxed_plugins::device::{
    DeviceConfig, DevicePlugin, DEFAULT_CACHE_CAPACITY, DEFAULT_MAX_RULES_BYTES,
    DEFAULT_MAX_UA_BYTES, DEFAULT_UPDATE_INTERVAL, DEFAULT_UPDATE_TIMEOUT,
};
use std::time::Duration;

fn loader(overrides: &[(&str, &str)]) -> ConfigLoader {
    let mut loader = ConfigLoader::testing();
    for (path, value) in overrides {
        loader = loader.with_override(path, *value).unwrap();
    }
    loader
}

fn section(overrides: &[(&str, &str)]) -> Result<std::sync::Arc<DeviceConfig>, String> {
    loader(overrides)
        .load()
        .unwrap()
        .config::<DeviceConfig>()
        .map_err(|error| error.to_string())
}

async fn check_and_start(overrides: &[(&str, &str)]) -> (String, String) {
    let probe = ProcessLocalProbe::new(loader(overrides).load().unwrap(), Vec::new());
    let checked = DevicePlugin::new()
        .check_config(&probe)
        .expect_err("the config check rejects invalid configuration")
        .to_string();
    let mut harness = PluginHarness::new();
    for (path, value) in overrides {
        harness = harness.config_override(path, *value);
    }
    let error = harness
        .plugin(DevicePlugin::new())
        .boot()
        .await
        .err()
        .expect("plugin start fails closed on invalid configuration");
    assert!(error.is_configuration(), "{error}");
    (checked, error.to_string())
}

#[test]
fn defaults_work_without_external_files_and_match_constants() {
    let config = section(&[]).unwrap();
    assert!(config.rules_path.is_none());
    assert_eq!(config.max_ua_bytes, DEFAULT_MAX_UA_BYTES);
    assert_eq!(config.cache_capacity, DEFAULT_CACHE_CAPACITY);
    assert!(config.builtin_fallback);
    assert_eq!(config.update.url(), None);
    assert_eq!(config.update.interval, DEFAULT_UPDATE_INTERVAL);
    assert_eq!(config.update.timeout, DEFAULT_UPDATE_TIMEOUT);
    assert_eq!(config.update.sha256(), None);
    assert_eq!(config.update.max_rules_bytes, DEFAULT_MAX_RULES_BYTES);

    let enlarged = section(&[("device.update.max_rules_bytes", "33554432")]).unwrap();
    assert_eq!(enlarged.update.max_rules_bytes, 33_554_432);
}

#[test]
fn environment_overrides_file_and_defaults_for_device_config() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(root.path().join("config")).unwrap();
    std::fs::write(
        root.path().join("config/device.toml"),
        "max_ua_bytes = 512\ncache_capacity = 4096\n[update]\nurl = \"https://rules.example.com/device.json\"\ninterval = \"12h\"\n",
    )
    .unwrap();
    std::fs::write(
        root.path().join(".env"),
        "KXED__DEVICE__UPDATE__INTERVAL=6h\nKXED__DEVICE__CACHE_CAPACITY=2048\n",
    )
    .unwrap();
    let base = || ConfigLoader::testing().root(root.path()).read_files(true);
    let from_file = base().load().unwrap().config::<DeviceConfig>().unwrap();
    assert_eq!(from_file.max_ua_bytes, 512);
    assert_eq!(from_file.cache_capacity, 4096);
    assert_eq!(from_file.update.interval, Duration::from_secs(12 * 3_600));
    let from_env = base()
        .read_dotenv(true)
        .load()
        .unwrap()
        .config::<DeviceConfig>()
        .unwrap();
    assert_eq!(from_env.cache_capacity, 2048);
    assert_eq!(from_env.update.interval, Duration::from_secs(6 * 3_600));
    assert_eq!(
        from_env.update.url(),
        Some("https://rules.example.com/device.json")
    );
}

#[test]
fn invalid_keys_ranges_urls_and_digests_are_rejected_without_leaking_secrets() {
    let cases: [(&[(&str, &str)], &str); 8] = [
        (&[("device.max_ua_bytess", "512")], "max_ua_bytess"),
        (&[("device.max_ua_bytes", "16")], "max_ua_bytes must be"),
        (
            &[("device.update.url", "ftp://token@mirror.example.com/r.json")],
            "update.url must start with",
        ),
        (
            &[("device.update.interval", "0s")],
            "update.interval must be between",
        ),
        (
            &[("device.update.timeout", "10ms")],
            "update.timeout must be between",
        ),
        (
            &[("device.update.max_rules_bytes", "512")],
            "update.max_rules_bytes must be between",
        ),
        (
            &[("device.update.max_rules_bytes", "67108865")],
            "update.max_rules_bytes must be between",
        ),
        (
            &[("device.update.sha256", "not-a-valid-sha256")],
            "update.sha256 must be a 64-character",
        ),
    ];
    for (overrides, expected) in cases {
        let error = section(overrides).expect_err("config fails closed");
        assert!(error.contains(expected), "{overrides:?}: {error}");
        assert!(
            !error.contains("token@"),
            "secret URL must not leak: {error}"
        );
    }
}

#[tokio::test]
async fn missing_external_rules_file_fails_check_and_start_consistently() {
    let (checked, started) =
        check_and_start(&[("device.rules_path", "/nonexistent/kxed-device/rules.json")]).await;
    for error in [&checked, &started] {
        assert!(error.contains("is not an existing file"), "{error}");
    }
}

#[tokio::test]
async fn broken_external_rules_file_fails_plugin_start_as_configuration_error() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("broken.json");
    std::fs::write(&path, b"{not valid json").unwrap();
    let error = PluginHarness::new()
        .config_override("device.rules_path", &path)
        .plugin(DevicePlugin::new())
        .boot()
        .await
        .err()
        .expect("corrupted rules snapshot fails startup");
    assert!(error.is_configuration(), "{error}");
    assert!(error.to_string().contains("invalid JSON"), "{error}");
}

#[cfg(not(feature = "device-update"))]
#[tokio::test]
async fn update_url_without_device_update_feature_fails_check_and_start() {
    let (checked, started) = check_and_start(&[(
        "device.update.url",
        "https://secret@rules.example.com/snapshot.json",
    )])
    .await;
    for error in [&checked, &started] {
        assert!(error.contains("`device-update`"), "{error}");
        assert!(!error.contains("secret@"), "{error}");
    }
}

#[cfg(feature = "device-update")]
#[tokio::test]
async fn update_url_without_http_client_plugin_fails_check_and_start() {
    let (checked, started) = check_and_start(&[(
        "device.update.url",
        "https://secret@rules.example.com/snapshot.json",
    )])
    .await;
    for error in [&checked, &started] {
        assert!(error.contains("needs HttpClientPlugin"), "{error}");
        assert!(!error.contains("secret@"), "{error}");
    }
}
