//! `notify.*` 的缺省值、来源优先级与 fail-closed；`config check` 预检与 start 对同一份错误配置给出同一结论。

use crate::support::{seaorm, sqlite, FakePush};
use kxed_core::plugin::{Plugin, ProcessLocalProbe};
use kxed_core::testing::PluginHarness;
use kxed_core::ConfigLoader;
use kxed_plugins::notify::{NotifyConfig, NotifyPlugin};
use std::time::Duration;

fn section(overrides: &[(&str, serde_json::Value)]) -> Result<NotifyConfig, String> {
    let mut loader = ConfigLoader::testing();
    for (path, value) in overrides {
        loader = loader.with_override(path, value.clone()).unwrap();
    }
    let repository = loader.load().unwrap();
    repository
        .config::<NotifyConfig>()
        .map(|config| (*config).clone())
        .map_err(|error| error.to_string())
}

#[test]
fn defaults_lease_thirty_seconds_and_poll_twice_a_second() {
    let config = section(&[]).unwrap();
    assert_eq!(config, NotifyConfig::default());
    assert_eq!(
        (
            config.batch_size,
            config.delivery_concurrency,
            config.max_attempts
        ),
        (100, 8, 10),
        "{config:?}"
    );
    assert_eq!(config.lease_duration, Duration::from_secs(30));
    assert_eq!(config.poll_interval, Duration::from_millis(500));
    assert_eq!(config.max_backoff, Duration::from_secs(60));
    assert_eq!(
        config.dead_letter_retention,
        Duration::from_secs(7 * 86_400)
    );
}

/// `.env` 的 `KXED__NOTIFY__LEASE_DURATION` 覆盖 `config/notify.toml`，文件里的其他键保留。
#[test]
fn environment_values_override_the_file_and_defaults() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(root.path().join("config")).unwrap();
    std::fs::write(
        root.path().join("config/notify.toml"),
        "batch_size = 20\nlease_duration = \"45s\"\n",
    )
    .unwrap();
    std::fs::write(
        root.path().join(".env"),
        "KXED__NOTIFY__LEASE_DURATION=50s\n",
    )
    .unwrap();
    let loader = || ConfigLoader::testing().root(root.path()).read_files(true);
    let file = loader().load().unwrap().config::<NotifyConfig>().unwrap();
    assert_eq!(
        (file.batch_size, file.lease_duration, file.max_attempts),
        (20, Duration::from_secs(45), 10)
    );
    let env = loader()
        .read_dotenv(true)
        .load()
        .unwrap()
        .config::<NotifyConfig>()
        .unwrap();
    assert_eq!(
        (env.batch_size, env.lease_duration),
        (20, Duration::from_secs(50))
    );
}

#[test]
fn misspelled_keys_and_out_of_range_values_are_rejected() {
    let cases: [(&str, serde_json::Value); 17] = [
        ("notify.delivery_concurrency", 0.into()),
        ("notify.delivery_concurrency", 65.into()),
        ("notify.dead_letter_retention", "59s".into()),
        ("notify.dead_letter_retention", "366d".into()),
        ("notify.batch_size", 0.into()),
        ("notify.batch_size", 1_001.into()),
        ("notify.max_attempts", 0.into()),
        ("notify.max_attempts", 1_001.into()),
        ("notify.lease_duration", "999ms".into()),
        ("notify.lease_duration", "3601s".into()),
        ("notify.lease_duration", 30_000.into()),
        ("notify.poll_interval", "5ms".into()),
        ("notify.poll_interval", "61s".into()),
        ("notify.max_backoff", "1ms".into()),
        ("notify.lease_duration_ms", 30_000.into()),
        ("notify.batchsize", 10.into()),
        ("notify.enabled", true.into()),
    ];
    for (path, value) in cases {
        let error = section(&[(path, value)]).expect_err(path);
        assert!(error.contains("notify"), "{path}: {error}");
    }
    let equal = section(&[
        ("notify.lease_duration", "2s".into()),
        ("notify.poll_interval", "2s".into()),
        ("notify.max_backoff", "2s".into()),
    ])
    .expect_err("a poll interval equal to the lease");
    assert!(equal.contains("poll_interval"), "{equal}");

    let upper = section(&[
        ("notify.batch_size", 1_000.into()),
        ("notify.delivery_concurrency", 64.into()),
        ("notify.max_attempts", 1_000.into()),
        ("notify.lease_duration", "1h".into()),
        ("notify.max_backoff", "1h".into()),
        ("notify.dead_letter_retention", "365d".into()),
    ])
    .unwrap();
    assert_eq!((upper.batch_size, upper.max_attempts), (1_000, 1_000));
    assert_eq!(upper.delivery_concurrency, 64);
    assert_eq!(
        upper.dead_letter_retention,
        Duration::from_secs(365 * 86_400)
    );
    assert_eq!(upper.lease_duration, Duration::from_secs(3_600));
}

/// 同一份越界配置，预检与启动必须给出同一结论、同一类别。
#[tokio::test]
async fn the_config_check_and_start_reject_the_same_configuration() {
    let config = ConfigLoader::testing()
        .with_override("notify.batch_size", 0)
        .unwrap()
        .load()
        .unwrap();
    let probe = ProcessLocalProbe::new(config, Vec::new());
    let checked = NotifyPlugin::new()
        .check_config(&probe)
        .expect_err("the config check rejects a zero batch size");
    assert!(checked.to_string().contains("batch_size"), "{checked}");

    let db = sqlite();
    let harness = PluginHarness::new()
        .config_override("database.url", db.url.as_str())
        .config_override("notify.batch_size", 0)
        .state(FakePush::new().installed())
        .plugin(seaorm())
        .plugin(NotifyPlugin::new());
    match harness.boot().await {
        Ok(mut running) => {
            running.shutdown().await.unwrap();
            panic!("boot must fail closed on a zero batch size");
        }
        Err(error) => {
            assert!(error.to_string().contains("batch_size"), "{error}");
            assert!(error.is_configuration(), "{error}");
        }
    }
}
