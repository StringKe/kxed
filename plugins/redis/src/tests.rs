use super::*;
use crate::health::{HealthGate, HealthVerdict};
use kxed_core::plugin::{PluginManager, PluginPhase};
use kxed_core::ConfigLoader;

#[test]
fn config_builds_the_requested_bounded_pool() {
    let repository = ConfigLoader::testing()
        .with_override("redis.url", "redis://localhost:6379/2")
        .unwrap()
        .with_override("redis.pool_size", 11)
        .unwrap()
        .with_override("redis.max_command_buffer_len", 127)
        .unwrap()
        .load()
        .unwrap();
    let config = repository.section::<RedisConfig>().unwrap();
    let pool = config.build_pool().unwrap();
    assert_eq!(pool.size(), 11);
}

#[test]
fn zero_sized_pool_is_rejected() {
    let repository = ConfigLoader::testing()
        .with_override("redis.url", "redis://localhost:6379")
        .unwrap()
        .with_override("redis.pool_size", 0)
        .unwrap()
        .load()
        .unwrap();
    let error = repository
        .section::<RedisConfig>()
        .err()
        .expect("zero-sized pools must fail");
    assert!(error.to_string().contains("pool_size"));
}

#[test]
fn malformed_or_oversized_urls_are_rejected_without_echoing_secrets() {
    for value in [
        " redis://alice:secret@localhost:6379".to_owned(),
        "http://alice:secret@localhost:6379".to_owned(),
        format!("redis://alice:secret@{}.invalid", "x".repeat(8_192)),
    ] {
        let repository = ConfigLoader::testing()
            .with_override("redis.url", value)
            .unwrap()
            .load()
            .unwrap();
        let message = repository
            .section::<RedisConfig>()
            .err()
            .expect("invalid URL must fail")
            .to_string();
        assert!(message.contains("8192 bytes"));
        assert!(!message.contains("secret"));
    }
}

#[cfg(not(any(feature = "rustls", feature = "rustls-ring")))]
#[test]
fn tls_url_requires_a_compiled_tls_backend() {
    let repository = ConfigLoader::testing()
        .with_override("redis.url", "rediss://localhost:6379")
        .unwrap()
        .load()
        .unwrap();
    let error = repository
        .section::<RedisConfig>()
        .err()
        .expect("TLS URL without a TLS backend must fail");
    assert!(error.to_string().contains("invalid or unsupported"));
}

#[test]
fn resource_amplifying_configuration_is_rejected() {
    for (path, value) in [
        ("redis.pool_size", 257_u64),
        ("redis.command_timeout_ms", 300_001),
        ("redis.health_check_interval_secs", 86_401),
        ("redis.health_failure_threshold", 0),
        ("redis.health_failure_threshold", 101),
        ("redis.max_command_buffer_len", 65_537),
        ("redis.reconnect_min_delay_ms", 0),
        ("redis.reconnect_max_delay_ms", 300_001),
        ("redis.reconnect_backoff_base", 17),
    ] {
        let repository = ConfigLoader::testing()
            .with_override("redis.url", "redis://localhost:6379")
            .unwrap()
            .with_override(path, value)
            .unwrap()
            .load()
            .unwrap();
        assert!(repository.section::<RedisConfig>().is_err(), "{path}");
    }

    let repository = ConfigLoader::testing()
        .with_override("redis.url", "redis://localhost:6379")
        .unwrap()
        .with_override("redis.pool_size", 17)
        .unwrap()
        .with_override("redis.max_command_buffer_len", 65_536)
        .unwrap()
        .load()
        .unwrap();
    let error = repository
        .section::<RedisConfig>()
        .err()
        .expect("aggregate command buffer must fail");
    assert!(error.to_string().contains("multiplied"), "{error}");
}

#[tokio::test]
async fn invalid_url_failure_never_exposes_redis_credentials() {
    let repository = ConfigLoader::testing()
        .with_override(
            "redis.url",
            "http://alice:super-secret@example.invalid/not-redis",
        )
        .unwrap()
        .load()
        .unwrap();
    let mut manager = PluginManager::new();
    manager.provide_framework_state(repository).unwrap();
    manager.register(RedisPlugin::new()).unwrap();
    let error = manager.boot().await.unwrap_err();
    let message = error.to_string();
    assert!(message.contains("redis URL is invalid or unsupported"));
    assert!(!message.contains("super-secret"));
    assert!(matches!(
        error,
        kxed_core::plugin::PluginError::Lifecycle {
            phase: PluginPhase::Start,
            ..
        }
    ));
}

#[test]
fn health_failure_threshold_defaults_and_takes_the_override_without_echoing_the_url() {
    let repository = ConfigLoader::testing()
        .with_override("redis.url", "redis://localhost:6379")
        .unwrap()
        .load()
        .unwrap();
    assert_eq!(
        repository
            .section::<RedisConfig>()
            .unwrap()
            .health_failure_threshold,
        3
    );

    let overridden = ConfigLoader::testing()
        .with_override("redis.url", "redis://localhost:6379")
        .unwrap()
        .with_override("redis.health_failure_threshold", 7)
        .unwrap()
        .load()
        .unwrap();
    assert_eq!(
        overridden
            .section::<RedisConfig>()
            .unwrap()
            .health_failure_threshold,
        7
    );

    let rejected = ConfigLoader::testing()
        .with_override("redis.url", "redis://alice:super-secret@localhost:6379")
        .unwrap()
        .with_override("redis.health_failure_threshold", 101)
        .unwrap()
        .load()
        .unwrap();
    let message = rejected
        .section::<RedisConfig>()
        .err()
        .expect("out of range threshold must fail")
        .to_string();
    assert!(message.contains("health_failure_threshold"), "{message}");
    assert!(!message.contains("super-secret"), "{message}");
}

#[test]
fn health_degrades_only_after_consecutive_failures_and_recovers_on_one_success() {
    let mut gate = HealthGate::new(3);
    assert_eq!(gate.record(false), None);
    assert_eq!(gate.record(false), None);
    assert_eq!(gate.record(false), Some(HealthVerdict::NotReady));
    assert_eq!(gate.record(false), None);
    assert_eq!(gate.record(true), Some(HealthVerdict::Ready));

    assert_eq!(gate.record(false), None);
    assert_eq!(gate.record(false), None);
    assert_eq!(gate.record(true), None);
    assert_eq!(gate.record(false), None);
    assert_eq!(gate.record(false), None);
    assert_eq!(gate.record(false), Some(HealthVerdict::NotReady));
}

#[cfg(feature = "replicas")]
#[test]
fn replica_read_preference_is_configurable_and_fails_closed_on_conflicts() {
    let repository = ConfigLoader::testing()
        .with_override("redis.url", "redis-cluster://localhost:6379")
        .unwrap()
        .with_override("redis.replica.lazy_connections", false)
        .unwrap()
        .load()
        .unwrap();
    let config = repository.section::<RedisConfig>().unwrap();
    assert!(!config.replica.lazy_connections);
    assert!(config.build_pool().is_ok());

    let conflicting = ConfigLoader::testing()
        .with_override("redis.url", "redis-cluster://localhost:6379")
        .unwrap()
        .with_override("redis.replica.primary_fallback", false)
        .unwrap()
        .load()
        .unwrap();
    let message = conflicting
        .section::<RedisConfig>()
        .err()
        .expect("ignoring reconnection errors without primary fallback must fail")
        .to_string();
    assert!(message.contains("primary_fallback"), "{message}");
}
