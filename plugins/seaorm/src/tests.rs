use super::*;
use kxed_core::plugin::PluginManager;
#[cfg(any(feature = "postgres", feature = "mysql"))]
use kxed_core::plugin::PluginPhase;
use kxed_core::ConfigLoader;
#[cfg(any(feature = "postgres", feature = "mysql", feature = "sqlite"))]
use std::time::Duration;

#[cfg(feature = "postgres")]
const CONFIGURED_URL: &str = "postgres://alice:secret@localhost/example";
#[cfg(all(not(feature = "postgres"), feature = "mysql"))]
const CONFIGURED_URL: &str = "mysql://alice:secret@localhost/example";
#[cfg(all(not(feature = "postgres"), not(feature = "mysql"), feature = "sqlite"))]
const CONFIGURED_URL: &str = "sqlite:secret.db?mode=rwc";
#[cfg(not(any(feature = "postgres", feature = "mysql", feature = "sqlite")))]
const CONFIGURED_URL: &str = "unsupported://alice:secret@localhost/example";

#[cfg(feature = "sqlite")]
fn repository(url: &str) -> kxed_core::ConfigRepository {
    ConfigLoader::testing()
        .with_override("database.url", url)
        .unwrap()
        .load()
        .unwrap()
}

#[test]
#[cfg(any(feature = "postgres", feature = "mysql", feature = "sqlite"))]
fn config_maps_pool_limits_and_pings_only_idle_connections_on_acquire() {
    let loader = ConfigLoader::testing()
        .with_override("database.url", CONFIGURED_URL)
        .unwrap()
        .with_override("database.max_connections", 37)
        .unwrap()
        .with_override("database.min_connections", 4)
        .unwrap()
        .with_override("database.acquire_timeout_ms", 2_345)
        .unwrap()
        .with_override("database.idle_timeout_secs", 345)
        .unwrap()
        .with_override("database.max_lifetime_secs", 456)
        .unwrap()
        .with_override("database.sqlx_logging", true)
        .unwrap();
    #[cfg(feature = "postgres")]
    let loader = loader
        .with_override("database.statement_timeout_ms", 3_456)
        .unwrap();
    let repository = loader.load().unwrap();
    let config = repository.section::<DatabaseConfig>().unwrap();
    let options = config.connect_options();
    assert_eq!(options.get_max_connections(), Some(37));
    assert_eq!(options.get_min_connections(), Some(4));
    assert_eq!(options.get_connect_timeout(), None);
    assert_eq!(
        options.get_acquire_timeout(),
        Some(Duration::from_millis(2_345))
    );
    assert_eq!(
        options.get_idle_timeout(),
        Some(Some(Duration::from_secs(345)))
    );
    assert_eq!(
        options.get_max_lifetime(),
        Some(Some(Duration::from_secs(456)))
    );
    #[cfg(feature = "postgres")]
    assert_eq!(
        options.get_statement_timeout(),
        Some(Duration::from_millis(3_456))
    );
    assert!(options.get_sqlx_logging());
    assert!(!options.get_test_before_acquire());
    assert_eq!(
        options.get_test_before_acquire_if_idle_for(),
        Some(crate::config::IDLE_PING_AFTER)
    );
}

#[test]
#[cfg(any(feature = "postgres", feature = "mysql", feature = "sqlite"))]
fn invalid_pool_bounds_are_rejected() {
    let repository = ConfigLoader::testing()
        .with_override("database.url", CONFIGURED_URL)
        .unwrap()
        .with_override("database.max_connections", 2)
        .unwrap()
        .with_override("database.min_connections", 3)
        .unwrap()
        .load()
        .unwrap();
    let error = repository
        .section::<DatabaseConfig>()
        .err()
        .expect("invalid pool bounds must fail");
    assert!(error.to_string().contains("min_connections"));
}

/// SeaORM 把 connect_timeout 写进 SQLx 的 acquire_timeout 后又被 acquire_timeout 覆盖，这个 key 不能被静默接受。
#[test]
#[cfg(any(feature = "postgres", feature = "mysql", feature = "sqlite"))]
fn connect_timeout_and_unknown_keys_are_rejected_without_echoing_secrets() {
    for key in ["database.connect_timeout_ms", "database.acquire_timout_ms"] {
        let repository = ConfigLoader::testing()
            .with_override("database.url", CONFIGURED_URL)
            .unwrap()
            .with_override(key, 1_000)
            .unwrap()
            .load()
            .unwrap();
        let message = repository
            .section::<DatabaseConfig>()
            .err()
            .expect("unknown database keys must fail closed")
            .to_string();
        assert!(!message.contains("secret"), "{message}");
    }
}

#[test]
fn empty_whitespace_and_oversized_urls_are_rejected_without_echoing_secrets() {
    for value in [
        "".to_owned(),
        format!(" {CONFIGURED_URL}"),
        "unsupported://alice:secret@localhost/example".to_owned(),
        format!("{CONFIGURED_URL}{}", "x".repeat(8_192)),
    ] {
        let repository = ConfigLoader::testing()
            .with_override("database.url", value)
            .unwrap()
            .load()
            .unwrap();
        let message = repository
            .section::<DatabaseConfig>()
            .err()
            .expect("invalid URL bound must fail")
            .to_string();
        assert!(message.contains("8192 bytes"));
        assert!(!message.contains("secret"));
    }
}

#[test]
#[cfg(any(feature = "postgres", feature = "mysql", feature = "sqlite"))]
fn resource_amplifying_configuration_is_rejected() {
    for (path, value) in [
        ("database.max_connections", 257_u64),
        ("database.startup_timeout_ms", 300_001),
        ("database.health_check_interval_secs", 86_401),
        ("database.health_failure_threshold", 0),
        ("database.health_failure_threshold", 101),
        ("database.idle_timeout_secs", 31_536_001),
        ("database.statement_timeout_ms", 86_400_001),
    ] {
        let repository = ConfigLoader::testing()
            .with_override("database.url", CONFIGURED_URL)
            .unwrap()
            .with_override(path, value)
            .unwrap()
            .load()
            .unwrap();
        assert!(repository.section::<DatabaseConfig>().is_err(), "{path}");
    }
}

#[cfg(feature = "sqlite")]
#[tokio::test]
async fn shutdown_closes_the_published_sqlite_pool() {
    let mut manager = PluginManager::new();
    manager
        .provide_framework_state(repository("sqlite::memory:"))
        .unwrap();
    manager.register(SeaOrmPlugin::new()).unwrap();
    manager.boot().await.unwrap();
    let connection = manager.app_state().require::<DatabaseConnection>().unwrap();
    connection.ping().await.unwrap();
    manager.shutdown().await.unwrap();
    assert!(connection.ping().await.is_err());
}

/// 借出未还的连接让连接池关闭一直等下去；shutdown 只等到归还检查期限之后，不耗尽其后 plugin 的预算。
#[cfg(feature = "sqlite")]
#[tokio::test]
async fn a_leaked_connection_does_not_hold_shutdown_until_the_deadline() {
    use sea_orm::TransactionTrait;
    let repository = ConfigLoader::testing()
        .with_override("database.url", "sqlite::memory:")
        .unwrap()
        .with_override("database.release_ping_timeout_ms", 2_000)
        .unwrap()
        .load()
        .unwrap();
    let mut manager = PluginManager::new();
    manager.provide_framework_state(repository).unwrap();
    manager.register(SeaOrmPlugin::new()).unwrap();
    manager.boot().await.unwrap();
    let connection = manager.app_state().require::<DatabaseConnection>().unwrap();
    let leaked = connection.begin().await.unwrap();

    let started = std::time::Instant::now();
    let error = manager.shutdown().await.unwrap_err();
    let elapsed = started.elapsed();
    assert!(
        elapsed >= Duration::from_secs(2) && elapsed < Duration::from_secs(4),
        "database close waited {elapsed:?} for a connection that is never returned"
    );
    assert!(
        error.to_string().contains("database close timed out"),
        "{error}"
    );
    drop(leaked);
}

#[cfg(feature = "sqlite")]
#[tokio::test]
async fn probe_failure_degrades_readiness_without_closing_admission() {
    let repository = ConfigLoader::testing()
        .with_override("database.url", "sqlite::memory:")
        .unwrap()
        .with_override("database.health_check_interval_secs", 1)
        .unwrap()
        .with_override("database.health_failure_threshold", 1)
        .unwrap()
        .load()
        .unwrap();
    let mut manager = PluginManager::new();
    manager.provide_framework_state(repository).unwrap();
    manager.register(SeaOrmPlugin::new()).unwrap();
    manager.boot().await.unwrap();
    let readiness = manager.readiness();
    assert!(readiness.is_ready());

    let connection = manager.app_state().require::<DatabaseConnection>().unwrap();
    connection.close_by_ref().await.unwrap();
    let mut degraded = false;
    for _ in 0..200 {
        if readiness.statuses().iter().any(|status| !status.ready) {
            degraded = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(degraded, "health probe never observed the closed pool");
    assert!(
        readiness.is_ready(),
        "dependency probe must not close process admission"
    );
    manager.shutdown().await.unwrap();
}

#[cfg(any(feature = "postgres", feature = "mysql"))]
#[tokio::test]
async fn startup_failure_never_exposes_database_credentials() {
    #[cfg(feature = "postgres")]
    let url = "postgres://alice:super-secret@127.0.0.1:1/database";
    #[cfg(all(not(feature = "postgres"), feature = "mysql"))]
    let url = "mysql://alice:super-secret@127.0.0.1:1/database";
    let repository = ConfigLoader::testing()
        .with_override("database.url", url)
        .unwrap()
        .with_override("database.startup_timeout_ms", 250)
        .unwrap()
        .with_override("database.acquire_timeout_ms", 100)
        .unwrap()
        .load()
        .unwrap();
    let mut manager = PluginManager::new();
    manager.provide_framework_state(repository).unwrap();
    manager.register(SeaOrmPlugin::new()).unwrap();
    let error = manager.boot().await.unwrap_err();
    let message = error.to_string();
    assert!(
        message.contains("database connection failed")
            || message.contains("database startup timed out")
    );
    assert!(!message.contains("super-secret"));
    assert!(matches!(
        error,
        kxed_core::plugin::PluginError::Lifecycle {
            phase: PluginPhase::Start,
            ..
        }
    ));
}

/// 缺少 `database` 配置时 start 失败，回滚中的 shutdown 没有连接要关，不能再因读不到配置把错误改成回滚失败。
#[tokio::test]
async fn a_missing_database_section_fails_at_start_without_a_rollback_error() {
    let repository = ConfigLoader::testing().load().unwrap();
    let mut manager = PluginManager::new();
    manager.provide_framework_state(repository).unwrap();
    manager.register(SeaOrmPlugin::new()).unwrap();
    let error = manager.boot().await.unwrap_err();
    assert!(
        matches!(
            error,
            kxed_core::plugin::PluginError::Lifecycle {
                phase: PluginPhase::Start,
                ..
            }
        ),
        "{error}"
    );
}

#[test]
#[cfg(any(feature = "postgres", feature = "mysql", feature = "sqlite"))]
fn health_failure_threshold_defaults_and_takes_the_override_without_echoing_secrets() {
    let repository = ConfigLoader::testing()
        .with_override("database.url", CONFIGURED_URL)
        .unwrap()
        .load()
        .unwrap();
    assert_eq!(
        repository
            .section::<DatabaseConfig>()
            .unwrap()
            .health_failure_threshold,
        3
    );

    let overridden = ConfigLoader::testing()
        .with_override("database.url", CONFIGURED_URL)
        .unwrap()
        .with_override("database.health_failure_threshold", 5)
        .unwrap()
        .load()
        .unwrap();
    assert_eq!(
        overridden
            .section::<DatabaseConfig>()
            .unwrap()
            .health_failure_threshold,
        5
    );

    let rejected = ConfigLoader::testing()
        .with_override("database.url", CONFIGURED_URL)
        .unwrap()
        .with_override("database.health_failure_threshold", 101)
        .unwrap()
        .load()
        .unwrap();
    let message = rejected
        .section::<DatabaseConfig>()
        .err()
        .expect("out of range threshold must fail")
        .to_string();
    assert!(message.contains("health_failure_threshold"), "{message}");
    assert!(!message.contains("secret"), "{message}");
}
