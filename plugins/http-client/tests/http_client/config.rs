//! `http_client.*` 的缺省值、来源优先级与 fail-closed；`config check` 预检与 start 对同一份错误配置给出同一结论。

use kxed_core::plugin::{Plugin, ProcessLocalProbe};
use kxed_core::testing::PluginHarness;
use kxed_core::ConfigLoader;
use kxed_plugin_http_client::{HttpClientPlugin, HttpClientSettings};
use std::time::Duration;

fn section(overrides: &[(&str, &str)]) -> Result<HttpClientSettings, String> {
    let mut loader = ConfigLoader::testing();
    for (path, value) in overrides {
        loader = loader.with_override(path, *value).unwrap();
    }
    let repository = loader.load().unwrap();
    repository
        .config::<HttpClientSettings>()
        .map(|settings| (*settings).clone())
        .map_err(|error| error.to_string())
}

#[test]
fn defaults_give_ten_seconds_per_attempt_and_a_kxed_user_agent() {
    let settings = section(&[]).unwrap();
    assert_eq!(settings.timeout, Duration::from_secs(10));
    assert_eq!(settings.connect_timeout, Duration::from_secs(3));
    assert_eq!(settings.max_in_flight, 128);
    assert_eq!(settings.max_in_flight_response_bytes, 256 * 1024 * 1024);
    assert!(!settings.deny_private_targets);
    let fallback = HttpClientSettings::default();
    assert_eq!(
        (
            fallback.max_in_flight,
            fallback.max_in_flight_response_bytes,
            fallback.deny_private_targets
        ),
        (
            settings.max_in_flight,
            settings.max_in_flight_response_bytes,
            settings.deny_private_targets
        )
    );
    assert!(
        settings.user_agent.starts_with("kxed/"),
        "{}",
        settings.user_agent
    );
    let fallback = HttpClientSettings::default();
    assert_eq!(
        (
            fallback.timeout,
            fallback.connect_timeout,
            fallback.user_agent
        ),
        (
            settings.timeout,
            settings.connect_timeout,
            settings.user_agent
        )
    );
}

/// `.env` 的 `KXED__HTTP_CLIENT__TIMEOUT` 覆盖 `config/http_client.toml`，文件里的其他键保留。
#[test]
fn environment_values_override_the_file_and_defaults() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(root.path().join("config")).unwrap();
    std::fs::write(
        root.path().join("config/http_client.toml"),
        "timeout = \"20s\"\nuser_agent = \"billing/2.1\"\nmax_in_flight = 32\nmax_in_flight_response_bytes = 33554432\ndeny_private_targets = true\n",
    )
    .unwrap();
    std::fs::write(
        root.path().join(".env"),
        "KXED__HTTP_CLIENT__TIMEOUT=5s\nKXED__HTTP_CLIENT__MAX_IN_FLIGHT=8\nKXED__HTTP_CLIENT__MAX_IN_FLIGHT_RESPONSE_BYTES=67108864\nKXED__HTTP_CLIENT__DENY_PRIVATE_TARGETS=false\n",
    )
    .unwrap();
    let loader = || ConfigLoader::testing().root(root.path()).read_files(true);
    let file = loader()
        .load()
        .unwrap()
        .config::<HttpClientSettings>()
        .unwrap();
    assert_eq!(
        (file.timeout, file.user_agent.as_str(), file.max_in_flight),
        (Duration::from_secs(20), "billing/2.1", 32)
    );
    assert_eq!(file.max_in_flight_response_bytes, 32 * 1024 * 1024);
    assert!(file.deny_private_targets);
    let env = loader()
        .read_dotenv(true)
        .load()
        .unwrap()
        .config::<HttpClientSettings>()
        .unwrap();
    assert_eq!(
        (env.timeout, env.user_agent.as_str(), env.max_in_flight),
        (Duration::from_secs(5), "billing/2.1", 8)
    );
    assert_eq!(env.max_in_flight_response_bytes, 64 * 1024 * 1024);
    assert!(!env.deny_private_targets);
}

/// 不是 bool 的取值整段失败，错误里不回显原值。
#[tokio::test]
async fn a_non_boolean_deny_private_targets_fails_the_check_and_the_start_alike() {
    let loader = || {
        ConfigLoader::testing()
            .with_override("http_client.deny_private_targets", "sometimes")
            .unwrap()
    };
    let probe = ProcessLocalProbe::new(loader().load().unwrap(), Vec::new());
    let checked = HttpClientPlugin::new()
        .check_config(&probe)
        .expect_err("the config check rejects a non-boolean")
        .to_string();
    assert!(
        checked.contains("http_client.deny_private_targets"),
        "{checked}"
    );
    assert!(!checked.contains("sometimes"), "{checked}");
    let error = PluginHarness::new()
        .config_override("http_client.deny_private_targets", "sometimes")
        .plugin(HttpClientPlugin::new())
        .boot()
        .await
        .err()
        .expect("a non-boolean fails closed");
    assert!(error.is_configuration(), "{error}");
    assert!(
        error
            .to_string()
            .contains("http_client.deny_private_targets"),
        "{error}"
    );
    assert!(!error.to_string().contains("sometimes"), "{error}");
}

#[test]
fn misspelled_keys_out_of_range_timeouts_and_bad_user_agents_are_rejected() {
    let cases: [(&[(&str, &str)], &str); 10] = [
        (
            &[("http_client.max_in_flight", "0")],
            "max_in_flight must be between",
        ),
        (
            &[("http_client.max_in_flight", "65537")],
            "max_in_flight must be between",
        ),
        (
            &[("http_client.max_in_flight_response_bytes", "16777215")],
            "max_in_flight_response_bytes must be between",
        ),
        (
            &[("http_client.max_in_flight_response_bytes", "68719476737")],
            "max_in_flight_response_bytes must be between",
        ),
        (&[("http_client.timout", "5s")], "timout"),
        (&[("http_client.timeout", "0s")], "timeout must be between"),
        (
            &[("http_client.timeout", "301s")],
            "timeout must be between",
        ),
        (
            &[
                ("http_client.timeout", "2s"),
                ("http_client.connect_timeout", "3s"),
            ],
            "connect_timeout must be between",
        ),
        (&[("http_client.user_agent", " ")], "user_agent"),
        (&[("http_client.user_agent", "bad\nagent")], "user_agent"),
    ];
    for (overrides, expected) in cases {
        let error = section(overrides).expect_err("the section fails closed");
        assert!(error.contains(expected), "{overrides:?}: {error}");
    }
}

#[tokio::test]
async fn a_bad_section_fails_the_config_check_and_the_start_alike() {
    let loader = || {
        ConfigLoader::testing()
            .with_override("http_client.timeout", "0s")
            .unwrap()
    };
    let probe = ProcessLocalProbe::new(loader().load().unwrap(), Vec::new());
    let checked = HttpClientPlugin::new()
        .check_config(&probe)
        .expect_err("the config check rejects the timeout")
        .to_string();
    assert!(checked.contains("timeout must be between"), "{checked}");
    let error = PluginHarness::new()
        .config_override("http_client.timeout", "0s")
        .plugin(HttpClientPlugin::new())
        .boot()
        .await
        .err()
        .expect("a bad timeout fails closed");
    assert!(
        error.to_string().contains("timeout must be between"),
        "{error}"
    );
    assert!(error.is_configuration(), "{error}");
    let fine = ProcessLocalProbe::new(ConfigLoader::testing().load().unwrap(), Vec::new());
    HttpClientPlugin::new()
        .check_config(&fine)
        .expect("defaults pass the check");
}
