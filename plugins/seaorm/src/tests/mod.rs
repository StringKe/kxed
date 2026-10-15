use super::*;
use kxed_core::plugin::PluginManager;
use kxed_core::plugin::PluginPhase;
use kxed_core::ConfigLoader;
#[cfg(any(feature = "postgres", feature = "mysql", feature = "sqlite"))]
use std::time::Duration;

mod backend;
mod error;
mod journal;
mod limit;
mod log;
mod slow_statement;
mod sqlite;

#[cfg(feature = "postgres")]
pub(crate) const CONFIGURED_URL: &str = "postgres://alice:secret@localhost/example";
#[cfg(all(not(feature = "postgres"), feature = "mysql"))]
pub(crate) const CONFIGURED_URL: &str = "mysql://alice:secret@localhost/example";
#[cfg(all(not(feature = "postgres"), not(feature = "mysql"), feature = "sqlite"))]
pub(crate) const CONFIGURED_URL: &str = "sqlite:secret.db?mode=rwc";
#[cfg(not(any(feature = "postgres", feature = "mysql", feature = "sqlite")))]
pub(crate) const CONFIGURED_URL: &str = "unsupported://alice:secret@localhost/example";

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
        .with_override("database.acquire_timeout", "2345ms")
        .unwrap()
        .with_override("database.idle_timeout", "345s")
        .unwrap()
        .with_override("database.max_lifetime", "456s")
        .unwrap()
        .with_override("database.sqlx_logging", true)
        .unwrap();
    #[cfg(feature = "postgres")]
    let loader = loader
        .with_override("database.statement_timeout", "3456ms")
        .unwrap();
    let repository = loader.load().unwrap();
    let config = repository.config::<DatabaseConfig>().unwrap();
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
        .config::<DatabaseConfig>()
        .err()
        .expect("invalid pool bounds must fail");
    assert!(error.to_string().contains("min_connections"));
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
            .config::<DatabaseConfig>()
            .err()
            .expect("invalid URL bound must fail")
            .to_string();
        assert!(message.contains("8192 bytes"));
        assert!(!message.contains("secret"));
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

/// 应用先建的池原样成为 state：plugin 自己连 `sqlite::memory:` 会得到另一个空库，看不到池里已建的表。
#[cfg(feature = "sqlite")]
#[tokio::test]
async fn a_supplied_pool_is_published_probed_and_closed() {
    use sea_orm::ConnectionTrait;
    let mut options = sea_orm::ConnectOptions::new("sqlite::memory:");
    options.max_connections(2);
    let supplied = sea_orm::Database::connect(options).await.unwrap();
    supplied
        .execute_unprepared("CREATE TABLE notes (body TEXT NOT NULL)")
        .await
        .unwrap();
    let mut manager = PluginManager::new();
    manager
        .provide_framework_state(repository("sqlite::memory:"))
        .unwrap();
    manager
        .register(SeaOrmPlugin::from_connection(supplied.clone()))
        .unwrap();
    manager.boot().await.unwrap();
    assert!(manager.readiness().is_ready());
    let published = manager.app_state().require::<DatabaseConnection>().unwrap();
    published
        .execute_unprepared("INSERT INTO notes (body) VALUES ('kept')")
        .await
        .unwrap();
    manager.shutdown().await.unwrap();
    assert!(supplied.ping().await.is_err());
}

/// 借出未还的连接让连接池关闭一直等下去；shutdown 只等到归还检查期限之后，不耗尽其后 plugin 的预算。
#[cfg(feature = "sqlite")]
#[tokio::test]
async fn a_leaked_connection_does_not_hold_shutdown_until_the_deadline() {
    use sea_orm::TransactionTrait;
    let repository = ConfigLoader::testing()
        .with_override("database.url", "sqlite::memory:")
        .unwrap()
        .with_override("database.release_ping_timeout", "2s")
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
        elapsed >= Duration::from_secs(2),
        "database close gave up after {elapsed:?}, before the release check deadline"
    );
    // 借出的连接直到断言之后才释放，shutdown 能返回只可能是归还检查期限到期，而不是连接被归还。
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
        .with_override("database.health_check_interval", "1s")
        .unwrap()
        .with_override("database.health_check_failure_threshold", 1)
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
        .with_override("database.startup_timeout", "250ms")
        .unwrap()
        .with_override("database.acquire_timeout", "100ms")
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

#[tokio::test]
async fn a_missing_database_section_fails_before_start_as_a_configuration_error() {
    let repository = ConfigLoader::testing().load().unwrap();
    let mut manager = PluginManager::new();
    manager.provide_framework_state(repository).unwrap();
    manager.register(SeaOrmPlugin::new()).unwrap();
    let error = manager.boot().await.unwrap_err();
    assert!(
        matches!(
            error,
            kxed_core::plugin::PluginError::Lifecycle {
                phase: PluginPhase::Build,
                ..
            }
        ),
        "{error}"
    );
    assert!(error.is_configuration(), "{error}");
}

#[test]
#[cfg(any(feature = "postgres", feature = "mysql", feature = "sqlite"))]
fn health_check_failure_threshold_defaults_and_takes_the_override_without_echoing_secrets() {
    let repository = ConfigLoader::testing()
        .with_override("database.url", CONFIGURED_URL)
        .unwrap()
        .load()
        .unwrap();
    assert_eq!(
        repository
            .config::<DatabaseConfig>()
            .unwrap()
            .health_check_failure_threshold,
        3
    );

    let overridden = ConfigLoader::testing()
        .with_override("database.url", CONFIGURED_URL)
        .unwrap()
        .with_override("database.health_check_failure_threshold", 5)
        .unwrap()
        .load()
        .unwrap();
    assert_eq!(
        overridden
            .config::<DatabaseConfig>()
            .unwrap()
            .health_check_failure_threshold,
        5
    );

    let rejected = ConfigLoader::testing()
        .with_override("database.url", CONFIGURED_URL)
        .unwrap()
        .with_override("database.health_check_failure_threshold", 101)
        .unwrap()
        .load()
        .unwrap();
    let message = rejected
        .config::<DatabaseConfig>()
        .err()
        .expect("out of range threshold must fail")
        .to_string();
    assert!(
        message.contains("health_check_failure_threshold"),
        "{message}"
    );
    assert!(!message.contains("secret"), "{message}");
}
