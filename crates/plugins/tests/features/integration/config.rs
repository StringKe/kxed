//! `features.*` 的缺省值、来源优先级与 fail-closed；`config check` 预检与 start 对同一份错误配置、同一份错误声明给出同一结论。

use crate::support::{declared, seaorm, sqlite};
use kxed_core::plugin::{Plugin, ProcessLocalProbe};
use kxed_core::testing::PluginHarness;
use kxed_core::ConfigLoader;
use kxed_plugins::features::{FeatureRollout, FeaturesConfig, FeaturesPlugin};
use std::time::Duration;

fn section(overrides: &[(&str, serde_json::Value)]) -> Result<FeaturesConfig, String> {
    let mut loader = ConfigLoader::testing();
    for (path, value) in overrides {
        loader = loader.with_override(path, value.clone()).unwrap();
    }
    let repository = loader.load().unwrap();
    repository
        .config::<FeaturesConfig>()
        .map(|config| (*config).clone())
        .map_err(|error| error.to_string())
}

#[test]
fn defaults_reload_every_five_seconds() {
    let config = section(&[]).unwrap();
    assert_eq!(config, FeaturesConfig::default());
    assert_eq!(config.refresh_interval, Duration::from_secs(5));
}

/// `.env` 的 `KXED__FEATURES__REFRESH_INTERVAL` 覆盖 `config/features.toml`。
#[test]
fn environment_values_override_the_file_and_defaults() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(root.path().join("config")).unwrap();
    std::fs::write(
        root.path().join("config/features.toml"),
        "refresh_interval = \"30s\"\n",
    )
    .unwrap();
    std::fs::write(
        root.path().join(".env"),
        "KXED__FEATURES__REFRESH_INTERVAL=45s\n",
    )
    .unwrap();
    let loader = || ConfigLoader::testing().root(root.path()).read_files(true);
    let file = loader().load().unwrap().config::<FeaturesConfig>().unwrap();
    assert_eq!(file.refresh_interval, Duration::from_secs(30));
    let env = loader()
        .read_dotenv(true)
        .load()
        .unwrap()
        .config::<FeaturesConfig>()
        .unwrap();
    assert_eq!(env.refresh_interval, Duration::from_secs(45));
}

#[test]
fn misspelled_keys_and_out_of_range_values_are_rejected() {
    let cases: [(&str, serde_json::Value); 5] = [
        ("features.refresh_interval", "9ms".into()),
        ("features.refresh_interval", "601s".into()),
        ("features.refresh_interval", 5_000.into()),
        ("features.refresh_interval_ms", 5_000.into()),
        ("features.enabled", true.into()),
    ];
    for (path, value) in cases {
        let error = section(&[(path, value)]).expect_err(path);
        assert!(error.contains("features"), "{path}: {error}");
    }
    let bounds = [
        ("10ms", Duration::from_millis(10)),
        ("10m", Duration::from_secs(600)),
    ];
    for (text, expected) in bounds {
        let config = section(&[("features.refresh_interval", text.into())]).unwrap();
        assert_eq!(config.refresh_interval, expected);
    }
}

async fn start_error(harness: PluginHarness) -> kxed_core::testing::PluginHarnessError {
    match harness.boot().await {
        Ok(mut running) => {
            running.shutdown().await.unwrap();
            panic!("boot must fail closed");
        }
        Err(error) => error,
    }
}

/// 同一份越界配置，预检与启动给出同一结论、同一类别。
#[tokio::test]
async fn the_config_check_and_start_reject_the_same_configuration() {
    let config = ConfigLoader::testing()
        .with_override("features.refresh_interval", "1ms")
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
    assert!(FeaturesPlugin::check_type_config(&probe).is_err());

    let db = sqlite();
    let harness = PluginHarness::new()
        .config_override("database.url", db.url.as_str())
        .config_override("features.refresh_interval", "1ms")
        .plugin(seaorm())
        .plugin(declared());
    let error = start_error(harness).await;
    assert!(error.to_string().contains("refresh_interval"), "{error}");
    assert!(error.is_configuration(), "{error}");
}

/// 名字不合规、重复声明与超过 100 的百分比：预检与启动同一条配置错误。
#[tokio::test]
async fn the_config_check_and_start_reject_the_same_declarations() {
    let declarations = [
        (
            FeaturesPlugin::new().with_feature("Billing V2", FeatureRollout::all()),
            "not a valid feature name",
        ),
        (
            FeaturesPlugin::new()
                .with_feature("beta", FeatureRollout::all())
                .with_feature("beta", FeatureRollout::none()),
            "declared twice",
        ),
        (
            FeaturesPlugin::new().with_feature("beta", FeatureRollout::percent(101)),
            "more than 100 percent",
        ),
    ];
    for (plugin, expected) in declarations {
        let probe = ProcessLocalProbe::new(ConfigLoader::testing().load().unwrap(), Vec::new());
        let checked = plugin.check_config(&probe).expect_err(expected);
        assert!(checked.to_string().contains(expected), "{checked}");
        assert!(checked.is_configuration(), "{checked}");

        let db = sqlite();
        let harness = PluginHarness::new()
            .config_override("database.url", db.url.as_str())
            .plugin(seaorm())
            .plugin(plugin);
        let error = start_error(harness).await;
        assert!(error.to_string().contains(expected), "{error}");
        assert!(error.is_configuration(), "{error}");
    }
}
