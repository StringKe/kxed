//! `ip.*` 的缺省值、来源优先级、脱敏与 fail-closed；`config check` 预检与 start 对同一份错误配置给出同一结论。

use crate::support::{fixture, COUNTRY};
use kxed_core::plugin::{Plugin, ProcessLocalProbe};
use kxed_core::testing::PluginHarness;
use kxed_core::ConfigLoader;
use kxed_plugins::client_meta::{ClientMetaConfig, ClientMetaPlugin};
use std::time::Duration;

fn loader(overrides: &[(&str, &str)]) -> ConfigLoader {
    let mut loader = ConfigLoader::testing();
    for (path, value) in overrides {
        loader = loader.with_override(path, *value).unwrap();
    }
    loader
}

fn section(overrides: &[(&str, &str)]) -> Result<std::sync::Arc<ClientMetaConfig>, String> {
    loader(overrides)
        .load()
        .unwrap()
        .config::<ClientMetaConfig>()
        .map_err(|error| error.to_string())
}

/// 预检与启动各跑一次，返回两边的错误文本；两边都必须是配置错误。
async fn check_and_start(overrides: &[(&str, &str)]) -> (String, String) {
    let probe = ProcessLocalProbe::new(loader(overrides).load().unwrap(), Vec::new());
    let checked = ClientMetaPlugin::new()
        .check_config(&probe)
        .expect_err("the config check rejects it")
        .to_string();
    let mut harness = PluginHarness::new();
    for (path, value) in overrides {
        harness = harness.config_override(path, *value);
    }
    let error = harness
        .plugin(ClientMetaPlugin::new())
        .boot()
        .await
        .err()
        .expect("the start fails closed");
    assert!(error.is_configuration(), "{error}");
    (checked, error.to_string())
}

#[test]
fn defaults_need_a_database_and_update_daily_once_a_url_is_set() {
    #[cfg(not(feature = "client-meta-device"))]
    {
        let error = section(&[])
            .err()
            .expect("an empty database path fails closed");
        assert!(
            error.contains("ip.database must name a local MMDB file"),
            "{error}"
        );
    }
    let database = fixture(COUNTRY);
    let settings = section(&[("client_meta.ip.database", database.to_str().unwrap())]).unwrap();
    assert_eq!(settings.ip.database, database);
    assert_eq!(settings.ip.update.url(), None);
    assert_eq!(settings.ip.update.interval, Duration::from_secs(86_400));
}

/// `.env` 的 `KXED__CLIENT_META__IP__UPDATE__INTERVAL` 覆盖 `config/client_meta.toml`，文件里的其他键保留。
#[test]
fn environment_values_override_the_file_and_defaults() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(root.path().join("config")).unwrap();
    std::fs::write(
        root.path().join("config/client_meta.toml"),
        "[ip]\ndatabase = \"data/country.mmdb\"\n[ip.update]\nurl = \"https://mirror.example.com/country.mmdb\"\ninterval = \"12h\"\n",
    )
    .unwrap();
    std::fs::write(
        root.path().join(".env"),
        "KXED__CLIENT_META__IP__UPDATE__INTERVAL=6h\n",
    )
    .unwrap();
    let loader = || ConfigLoader::testing().root(root.path()).read_files(true);
    let file = loader()
        .load()
        .unwrap()
        .config::<ClientMetaConfig>()
        .unwrap();
    assert_eq!(file.ip.database.to_str(), Some("data/country.mmdb"));
    assert_eq!(
        file.ip.update.url(),
        Some("https://mirror.example.com/country.mmdb")
    );
    assert_eq!(file.ip.update.interval, Duration::from_secs(12 * 3_600));
    let env = loader()
        .read_dotenv(true)
        .load()
        .unwrap()
        .config::<ClientMetaConfig>()
        .unwrap();
    assert_eq!(env.ip.update.interval, Duration::from_secs(6 * 3_600));
    assert_eq!(
        env.ip.update.url(),
        Some("https://mirror.example.com/country.mmdb")
    );
}

#[test]
fn misspelled_keys_bad_urls_and_out_of_range_intervals_are_rejected() {
    let database = fixture(COUNTRY);
    let database = database.to_str().unwrap();
    let cases: [(&[(&str, &str)], &str); 4] = [
        (
            &[
                ("client_meta.ip.database", database),
                ("client_meta.ip.databse", "x"),
            ],
            "databse",
        ),
        (
            &[
                ("client_meta.ip.database", database),
                (
                    "client_meta.ip.update.url",
                    "ftp://key@mirror.example.com/a.mmdb",
                ),
            ],
            "ip.update.url must start with",
        ),
        (
            &[
                ("client_meta.ip.database", database),
                ("client_meta.ip.update.interval", "0s"),
            ],
            "ip.update.interval must be between",
        ),
        (
            &[
                ("client_meta.ip.database", database),
                ("client_meta.ip.update.interval", "400d"),
            ],
            "ip.update.interval must be between",
        ),
    ];
    for (overrides, expected) in cases {
        let error = section(overrides).expect_err("the section fails closed");
        assert!(error.contains(expected), "{overrides:?}: {error}");
        assert!(!error.contains("key@"), "the URL is never echoed: {error}");
    }
}

#[tokio::test]
async fn a_missing_database_file_fails_the_check_and_the_start_alike() {
    let (checked, started) = check_and_start(&[(
        "client_meta.ip.database",
        "/nonexistent/kxed-ip/country.mmdb",
    )])
    .await;
    for error in [&checked, &started] {
        assert!(error.contains("is not an existing file"), "{error}");
    }
    let fine = ProcessLocalProbe::new(
        loader(&[(
            "client_meta.ip.database",
            fixture(COUNTRY).to_str().unwrap(),
        )])
        .load()
        .unwrap(),
        Vec::new(),
    );
    ClientMetaPlugin::new()
        .check_config(&fine)
        .expect("an existing file passes the check");
}

#[tokio::test]
async fn a_bad_interval_fails_the_check_and_the_start_alike() {
    let database = fixture(COUNTRY);
    let (checked, started) = check_and_start(&[
        ("client_meta.ip.database", database.to_str().unwrap()),
        ("client_meta.ip.update.interval", "0s"),
    ])
    .await;
    for error in [&checked, &started] {
        assert!(
            error.contains("ip.update.interval must be between"),
            "{error}"
        );
    }
}

/// 文件存在但不是 MMDB 只能在 start 里读出来，仍是配置错误，退出码与预检失败一致。
#[tokio::test]
async fn a_file_that_is_not_a_database_fails_the_start_as_a_configuration_error() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("broken.mmdb");
    std::fs::write(&path, b"not a MaxMind DB").unwrap();
    let error = PluginHarness::new()
        .config_override("client_meta.ip.database", &path)
        .plugin(ClientMetaPlugin::new())
        .boot()
        .await
        .err()
        .expect("a broken file fails closed");
    assert!(error.is_configuration(), "{error}");
    assert!(
        error.to_string().contains("is not a MaxMind DB file"),
        "{error}"
    );
    assert!(!error.to_string().contains("not a MaxMind DB\""), "{error}");
}

#[cfg(not(feature = "client-meta-update"))]
#[tokio::test]
async fn an_update_url_without_the_feature_fails_the_check_and_the_start_alike() {
    let database = fixture(COUNTRY);
    let (checked, started) = check_and_start(&[
        ("client_meta.ip.database", database.to_str().unwrap()),
        (
            "client_meta.ip.update.url",
            "https://key@mirror.example.com/a.mmdb",
        ),
    ])
    .await;
    for error in [&checked, &started] {
        assert!(error.contains("`client-meta-update`"), "{error}");
        assert!(!error.contains("key@"), "{error}");
    }
}

#[cfg(feature = "client-meta-update")]
#[tokio::test]
async fn an_update_url_without_the_http_client_fails_the_check_and_the_start_alike() {
    let database = fixture(COUNTRY);
    let (checked, started) = check_and_start(&[
        ("client_meta.ip.database", database.to_str().unwrap()),
        (
            "client_meta.ip.update.url",
            "https://key@mirror.example.com/a.mmdb",
        ),
    ])
    .await;
    for error in [&checked, &started] {
        assert!(error.contains("needs HttpClientPlugin"), "{error}");
        assert!(!error.contains("key@"), "{error}");
    }
}
