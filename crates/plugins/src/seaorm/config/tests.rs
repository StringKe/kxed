use crate::seaorm::tests::CONFIGURED_URL;
use crate::seaorm::DatabaseConfig;
use kxed_core::ConfigLoader;

fn rejected(path: &str, value: serde_json::Value) -> String {
    ConfigLoader::testing()
        .with_override("database.url", CONFIGURED_URL)
        .unwrap()
        .with_override(path, value)
        .unwrap()
        .load()
        .unwrap()
        .config::<DatabaseConfig>()
        .err()
        .unwrap_or_else(|| panic!("{path} must fail closed"))
        .to_string()
}

/// SeaORM 把 connect_timeout 写进 SQLx 的 acquire_timeout 后又被 acquire_timeout 覆盖，这个 key 不能被静默接受。
#[test]
fn connect_timeout_and_unknown_keys_are_rejected_without_echoing_secrets() {
    for key in [
        "database.connect_timeout",
        "database.acquire_timout",
        "database.startup_timeout_ms",
        "database.acquire_timeout_ms",
        "database.idle_timeout_secs",
        "database.max_lifetime_secs",
        "database.statement_timeout_ms",
        "database.health_check_interval_secs",
        "database.health_check_timeout_ms",
        "database.release_ping_timeout_ms",
    ] {
        let message = rejected(key, 1_000.into());
        assert!(!message.contains("secret"), "{message}");
        assert!(
            message.contains(key.trim_start_matches("database.")),
            "{message}"
        );
    }
}

#[test]
fn resource_amplifying_configuration_is_rejected() {
    for (path, value) in [
        ("database.max_connections", "257"),
        ("database.startup_timeout", "300001ms"),
        ("database.health_check_interval", "86401s"),
        ("database.health_check_failure_threshold", "0"),
        ("database.health_check_failure_threshold", "101"),
        ("database.idle_timeout", "366days"),
        ("database.statement_timeout", "86400001ms"),
        ("database.statement_timeout", "30000"),
    ] {
        let message = rejected(path, value.into());
        assert!(!message.contains("secret"), "{message}");
    }
}

#[test]
fn health_check_failure_threshold_defaults_and_takes_the_override_without_echoing_secrets() {
    let threshold = |overrides: &[(&str, serde_json::Value)]| {
        let loader = ConfigLoader::testing()
            .with_override("database.url", CONFIGURED_URL)
            .unwrap();
        let loader = overrides.iter().fold(loader, |loader, (path, value)| {
            loader.with_override(path, value.clone()).unwrap()
        });
        loader
            .load()
            .unwrap()
            .config::<DatabaseConfig>()
            .unwrap()
            .health_check_failure_threshold
    };
    assert_eq!(threshold(&[]), 3);
    assert_eq!(
        threshold(&[("database.health_check_failure_threshold", 5.into())]),
        5
    );
    let message = rejected("database.health_check_failure_threshold", 101.into());
    assert!(
        message.contains("health_check_failure_threshold"),
        "{message}"
    );
    assert!(!message.contains("secret"), "{message}");
}
