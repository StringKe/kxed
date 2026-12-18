use crate::support::{declared, seaorm, sqlite, start_error};
use kxed_core::plugin::{Plugin, ProcessLocalProbe};
use kxed_core::testing::PluginHarness;
use kxed_core::ConfigLoader;
use kxed_plugins::settings::{SettingsConfig, SettingsPlugin};
use std::time::Duration;

fn section(loader: ConfigLoader) -> Result<std::sync::Arc<SettingsConfig>, String> {
    loader
        .load()
        .unwrap()
        .config::<SettingsConfig>()
        .map_err(|error| error.to_string())
}

#[test]
fn defaults_reload_every_five_seconds() {
    let config = section(ConfigLoader::testing()).unwrap();
    assert_eq!(*config, SettingsConfig::default());
    assert_eq!(config.refresh_interval, Duration::from_secs(5));
}

/// `.env` 的 `KXED__SETTINGS__REFRESH_INTERVAL` 覆盖 `config/settings.toml`。
#[test]
fn environment_values_override_the_file_and_defaults() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(root.path().join("config")).unwrap();
    std::fs::write(
        root.path().join("config/settings.toml"),
        "refresh_interval = \"30s\"\n",
    )
    .unwrap();
    std::fs::write(
        root.path().join(".env"),
        "KXED__SETTINGS__REFRESH_INTERVAL=45s\n",
    )
    .unwrap();
    let loader = || ConfigLoader::testing().root(root.path()).read_files(true);
    let file = section(loader()).unwrap();
    assert_eq!(file.refresh_interval, Duration::from_secs(30));
    let env = section(loader().read_dotenv(true)).unwrap();
    assert_eq!(env.refresh_interval, Duration::from_secs(45));
}

#[test]
fn misspelled_keys_and_out_of_range_values_are_rejected() {
    let cases: [(&str, serde_json::Value); 5] = [
        ("settings.refresh_interval", "9ms".into()),
        ("settings.refresh_interval", "601s".into()),
        ("settings.refresh_interval", 5_000.into()),
        ("settings.refresh_interval_ms", 5_000.into()),
        ("settings.enabled", true.into()),
    ];
    for (path, value) in cases {
        let error =
            section(ConfigLoader::testing().with_override(path, value).unwrap()).expect_err(path);
        assert!(error.contains("settings"), "{path}: {error}");
    }
    let bounds = [
        ("10ms", Duration::from_millis(10)),
        ("10m", Duration::from_secs(600)),
    ];
    for (text, expected) in bounds {
        let config = section(
            ConfigLoader::testing()
                .with_override("settings.refresh_interval", text)
                .unwrap(),
        )
        .unwrap();
        assert_eq!(config.refresh_interval, expected);
    }
}

/// 同一份越界配置，预检与启动给出同一结论、同一类别。
#[tokio::test]
async fn the_config_check_and_start_reject_the_same_configuration() {
    let config = ConfigLoader::testing()
        .with_override("settings.refresh_interval", "1ms")
        .unwrap()
        .load()
        .unwrap();
    let probe = ProcessLocalProbe::new(config, Vec::new());
    let checked = declared()
        .check_config(&probe)
        .expect_err("the check rejects 1ms");
    assert!(
        checked.to_string().contains("refresh_interval"),
        "{checked}"
    );
    assert!(checked.is_configuration(), "{checked}");
    assert!(SettingsPlugin::check_type_config(&probe).is_err());

    let db = sqlite();
    let harness = PluginHarness::new()
        .config_override("database.url", db.url.as_str())
        .config_override("settings.refresh_interval", "1ms")
        .plugin(seaorm())
        .plugin(declared());
    let error = start_error(harness).await;
    assert!(error.to_string().contains("refresh_interval"), "{error}");
    assert!(error.is_configuration(), "{error}");
}
