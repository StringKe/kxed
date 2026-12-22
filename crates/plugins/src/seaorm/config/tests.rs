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

#[test]
fn tidb_session_preset_is_named_only_and_validates_mysql_url() {
    use crate::seaorm::{TiDbSessionPresetConfig, TiDbSessionPresetFailurePolicy};

    let primary_err = rejected("database.tidb_session_preset.enabled", true.into());
    assert!(
        primary_err.contains("tidb_session_preset"),
        "main database must reject tidb_session_preset: {primary_err}"
    );

    let unknown_sub = ConfigLoader::testing()
        .with_override("database.url", CONFIGURED_URL)
        .unwrap()
        .with_override("database.connections.admission.url", CONFIGURED_URL)
        .unwrap()
        .with_override(
            "database.connections.admission.tidb_session_preset.unknown",
            true,
        )
        .unwrap()
        .load()
        .unwrap()
        .config::<DatabaseConfig>()
        .err()
        .unwrap()
        .to_string();
    assert!(unknown_sub.contains("unknown"), "{unknown_sub}");

    let bad_policy = ConfigLoader::testing()
        .with_override("database.url", CONFIGURED_URL)
        .unwrap()
        .with_override("database.connections.admission.url", CONFIGURED_URL)
        .unwrap()
        .with_override(
            "database.connections.admission.tidb_session_preset.on_failure",
            "ignore",
        )
        .unwrap()
        .load()
        .unwrap()
        .config::<DatabaseConfig>()
        .err()
        .unwrap()
        .to_string();
    assert!(bad_policy.contains("on_failure"), "{bad_policy}");

    if !CONFIGURED_URL.starts_with("mysql:") {
        let non_mysql = ConfigLoader::testing()
            .with_override("database.url", CONFIGURED_URL)
            .unwrap()
            .with_override("database.connections.admission.url", CONFIGURED_URL)
            .unwrap()
            .with_override(
                "database.connections.admission.tidb_session_preset.enabled",
                true,
            )
            .unwrap()
            .load()
            .unwrap()
            .config::<DatabaseConfig>()
            .err()
            .unwrap()
            .to_string();
        assert!(
            non_mysql.contains("tidb_session_preset requires a mysql database URL"),
            "{non_mysql}"
        );
    }

    let plain = ConfigLoader::testing()
        .with_override("database.url", CONFIGURED_URL)
        .unwrap()
        .with_override("database.connections.other.url", CONFIGURED_URL)
        .unwrap()
        .load()
        .unwrap()
        .config::<DatabaseConfig>()
        .unwrap();
    assert_eq!(
        plain.tidb_session_preset,
        TiDbSessionPresetConfig::default()
    );
    assert_eq!(
        plain.connection("other").unwrap().tidb_session_preset,
        TiDbSessionPresetConfig::default()
    );
    assert_eq!(
        plain
            .connection("other")
            .unwrap()
            .tidb_session_preset
            .on_failure,
        TiDbSessionPresetFailurePolicy::Reject
    );
}

#[cfg(feature = "seaorm-mysql")]
#[test]
fn tidb_session_preset_parses_reject_and_fallback_on_named_mysql_connections() {
    use crate::seaorm::TiDbSessionPresetFailurePolicy;

    let mysql_url = "mysql://root:@127.0.0.1:4000/app";
    let config = ConfigLoader::testing()
        .with_override("database.url", mysql_url)
        .unwrap()
        .with_override("database.connections.strict_pool.url", mysql_url)
        .unwrap()
        .with_override(
            "database.connections.strict_pool.tidb_session_preset.enabled",
            true,
        )
        .unwrap()
        .with_override("database.connections.soft_pool.url", mysql_url)
        .unwrap()
        .with_override(
            "database.connections.soft_pool.tidb_session_preset.enabled",
            true,
        )
        .unwrap()
        .with_override(
            "database.connections.soft_pool.tidb_session_preset.on_failure",
            "fallback",
        )
        .unwrap()
        .with_override("database.connections.plain_pool.url", mysql_url)
        .unwrap()
        .load()
        .unwrap()
        .config::<DatabaseConfig>()
        .unwrap();

    assert!(!config.tidb_session_preset.enabled);
    let strict = config.connection("strict_pool").unwrap();
    assert!(strict.tidb_session_preset.enabled);
    assert_eq!(
        strict.tidb_session_preset.on_failure,
        TiDbSessionPresetFailurePolicy::Reject
    );
    let soft = config.connection("soft_pool").unwrap();
    assert!(soft.tidb_session_preset.enabled);
    assert_eq!(
        soft.tidb_session_preset.on_failure,
        TiDbSessionPresetFailurePolicy::Fallback
    );
    let plain = config.connection("plain_pool").unwrap();
    assert!(!plain.tidb_session_preset.enabled);
}

#[test]
fn auto_migrate_defaults_to_all_parses_all_modes_and_rejects_invalid() {
    use crate::seaorm::AutoMigrateMode;
    use kxed_core::ProcessRole;

    let load = |mode: Option<&str>| {
        let loader = ConfigLoader::testing()
            .with_override("database.url", CONFIGURED_URL)
            .unwrap();
        let loader = match mode {
            Some(mode) => loader.with_override("database.auto_migrate", mode).unwrap(),
            None => loader,
        };
        loader
            .load()
            .unwrap()
            .config::<DatabaseConfig>()
            .unwrap()
            .auto_migrate
    };

    assert_eq!(load(None), AutoMigrateMode::All);
    assert_eq!(load(Some("all")), AutoMigrateMode::All);
    assert_eq!(load(Some("worker_only")), AutoMigrateMode::WorkerOnly);
    assert_eq!(load(Some("off")), AutoMigrateMode::Off);

    for invalid in [
        serde_json::json!("web_only"),
        serde_json::json!("disabled"),
        serde_json::json!(true),
    ] {
        let message = rejected("database.auto_migrate", invalid);
        assert!(message.contains("auto_migrate"), "{message}");
        assert!(!message.contains("secret"), "{message}");
    }

    let cases = [
        (AutoMigrateMode::All, ProcessRole::All, true),
        (AutoMigrateMode::All, ProcessRole::Web, true),
        (AutoMigrateMode::All, ProcessRole::Worker, true),
        (AutoMigrateMode::WorkerOnly, ProcessRole::All, true),
        (AutoMigrateMode::WorkerOnly, ProcessRole::Web, false),
        (AutoMigrateMode::WorkerOnly, ProcessRole::Worker, true),
        (AutoMigrateMode::Off, ProcessRole::All, false),
        (AutoMigrateMode::Off, ProcessRole::Web, false),
        (AutoMigrateMode::Off, ProcessRole::Worker, false),
    ];
    for (mode, role, expected) in cases {
        assert_eq!(
            mode.should_migrate_on_startup(role),
            expected,
            "mode={mode:?} role={role:?}"
        );
    }
}
