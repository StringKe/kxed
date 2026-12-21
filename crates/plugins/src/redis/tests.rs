use super::*;
use kxed_core::plugin::{PluginManager, PluginPhase};
use kxed_core::ConfigLoader;

async fn pool(config: &RedisConfig) -> fred::clients::Pool {
    config
        .build_pool(config.client_config().await.unwrap())
        .unwrap()
}

#[tokio::test]
async fn pool_detects_black_holed_connections_within_the_command_timeout() {
    use fred::interfaces::ClientLike;
    let repository = ConfigLoader::testing()
        .with_override("redis.url", "redis://localhost:6379")
        .unwrap()
        .with_override("redis.command_timeout", "1500ms")
        .unwrap()
        .load()
        .unwrap();
    let pool = pool(&repository.config::<RedisConfig>().unwrap()).await;
    for client in pool.clients() {
        let connection = client.connection_config();
        let timeout = std::time::Duration::from_millis(1_500);
        assert_eq!(connection.unresponsive.max_timeout, Some(timeout));
        assert_eq!(connection.unresponsive.interval, timeout / 3);
        assert!(connection.tcp.keepalive.is_some());
        #[cfg(target_os = "linux")]
        assert_eq!(connection.tcp.user_timeout, Some(timeout));
    }
}

fn bounded(url: &str, pool: u64, buffer: u64) -> Result<std::sync::Arc<RedisConfig>, String> {
    ConfigLoader::testing()
        .with_override("redis.url", url)
        .unwrap()
        .with_override("redis.pool_size", pool)
        .unwrap()
        .with_override("redis.max_command_buffer_len", buffer)
        .unwrap()
        .load()
        .unwrap()
        .config::<RedisConfig>()
        .map_err(|error| error.to_string())
}

#[tokio::test]
async fn url_pool_and_command_buffer_limits_are_inclusive() {
    let host = "redis://alice:secret@";
    let tail = ".invalid:6379";
    let longest = format!(
        "{host}{}{tail}",
        "h".repeat(8_192 - host.len() - tail.len())
    );
    assert_eq!(longest.len(), 8_192);
    let largest =
        bounded(&longest, 256, 4_096).expect("the largest URL, pool and total buffer are accepted");
    assert_eq!(pool(&largest).await.size(), 256);
    let single = bounded("redis://localhost:6379", 16, 65_536)
        .expect("the largest per-connection buffer within the total budget is accepted");
    assert_eq!(single.max_command_buffer_len, 65_536);

    let oversized = format!(
        "{host}h{}{tail}",
        "h".repeat(8_192 - host.len() - tail.len())
    );
    let error = rejected(&oversized, 8, 128);
    assert!(
        error.contains("8192 bytes") && !error.contains("secret"),
        "{error}"
    );
    let error = rejected("redis://localhost:6379", 256, 4_097);
    assert!(error.contains("multiplied"), "{error}");
    let error = rejected("redis://localhost:6379", 257, 1);
    assert!(error.contains("pool_size"), "{error}");
}

fn rejected(url: &str, pool: u64, buffer: u64) -> String {
    let Err(error) = bounded(url, pool, buffer) else {
        panic!("pool {pool} with buffer {buffer} must fail");
    };
    error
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
        .config::<RedisConfig>()
        .err()
        .expect("zero-sized pools must fail");
    assert!(error.to_string().contains("pool_size"));
}

#[test]
fn malformed_or_oversized_urls_are_rejected_without_echoing_secrets() {
    for (value, expected) in [
        (
            " redis://alice:secret@localhost:6379".to_owned(),
            "8192 bytes",
        ),
        (
            "http://alice:secret@localhost:6379".to_owned(),
            "scheme is not supported",
        ),
        (
            format!("redis://alice:secret@{}.invalid", "x".repeat(8_192)),
            "8192 bytes",
        ),
    ] {
        let repository = ConfigLoader::testing()
            .with_override("redis.url", value)
            .unwrap()
            .load()
            .unwrap();
        let message = repository
            .config::<RedisConfig>()
            .err()
            .expect("invalid URL must fail")
            .to_string();
        assert!(message.contains(expected), "{message}");
        assert!(!message.contains("secret"), "{message}");
    }
}

#[cfg(not(any(feature = "redis-tls", feature = "redis-tls-ring")))]
#[test]
fn tls_url_requires_a_compiled_tls_backend() {
    let repository = ConfigLoader::testing()
        .with_override("redis.url", "rediss://localhost:6379")
        .unwrap()
        .load()
        .unwrap();
    let error = repository
        .config::<RedisConfig>()
        .err()
        .expect("TLS URL without a TLS backend must fail");
    assert!(error.to_string().contains("redis-tls"), "{error}");
}

#[test]
fn resource_amplifying_configuration_is_rejected() {
    for (path, value) in [
        ("redis.pool_size", serde_json::json!(257)),
        ("redis.command_timeout", serde_json::json!("300001ms")),
        ("redis.health_check_interval", serde_json::json!("86401s")),
        ("redis.health_check_failure_threshold", serde_json::json!(0)),
        (
            "redis.health_check_failure_threshold",
            serde_json::json!(101),
        ),
        ("redis.max_command_buffer_len", serde_json::json!(65_537)),
        ("redis.reconnect_initial_backoff", serde_json::json!("0s")),
        ("redis.reconnect_max_backoff", serde_json::json!("300001ms")),
        ("redis.reconnect_initial_backoff", serde_json::json!("31s")),
        ("redis.reconnect_backoff_base", serde_json::json!(17)),
        ("redis.command_timeout", serde_json::json!(5_000)),
        ("redis.startup_timeout_ms", serde_json::json!(10_000)),
        ("redis.connection_timeout_ms", serde_json::json!(5_000)),
        ("redis.command_timeout_ms", serde_json::json!(5_000)),
        ("redis.health_check_interval_secs", serde_json::json!(30)),
        ("redis.health_check_timeout_ms", serde_json::json!(2_000)),
        ("redis.reconnect_min_delay_ms", serde_json::json!(100)),
        ("redis.reconnect_max_delay_ms", serde_json::json!(30_000)),
    ] {
        let repository = ConfigLoader::testing()
            .with_override("redis.url", "redis://localhost:6379")
            .unwrap()
            .with_override(path, value)
            .unwrap()
            .load()
            .unwrap();
        assert!(repository.config::<RedisConfig>().is_err(), "{path}");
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
        .config::<RedisConfig>()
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
    assert!(
        message.contains("redis URL scheme is not supported"),
        "{message}"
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

#[test]
fn health_check_failure_threshold_defaults_and_takes_the_override_without_echoing_the_url() {
    let repository = ConfigLoader::testing()
        .with_override("redis.url", "redis://localhost:6379")
        .unwrap()
        .load()
        .unwrap();
    assert_eq!(
        repository
            .config::<RedisConfig>()
            .unwrap()
            .health_check_failure_threshold,
        3
    );

    let overridden = ConfigLoader::testing()
        .with_override("redis.url", "redis://localhost:6379")
        .unwrap()
        .with_override("redis.health_check_failure_threshold", 7)
        .unwrap()
        .load()
        .unwrap();
    assert_eq!(
        overridden
            .config::<RedisConfig>()
            .unwrap()
            .health_check_failure_threshold,
        7
    );

    let rejected = ConfigLoader::testing()
        .with_override("redis.url", "redis://alice:super-secret@localhost:6379")
        .unwrap()
        .with_override("redis.health_check_failure_threshold", 101)
        .unwrap()
        .load()
        .unwrap();
    let message = rejected
        .config::<RedisConfig>()
        .err()
        .expect("out of range threshold must fail")
        .to_string();
    assert!(
        message.contains("health_check_failure_threshold"),
        "{message}"
    );
    assert!(!message.contains("super-secret"), "{message}");
}

#[cfg(feature = "redis-replicas")]
#[tokio::test]
async fn replica_read_preference_is_configurable_and_fails_closed_on_conflicts() {
    let repository = ConfigLoader::testing()
        .with_override("redis.url", "redis-cluster://localhost:6379")
        .unwrap()
        .with_override("redis.replica.lazy_connections", false)
        .unwrap()
        .load()
        .unwrap();
    let config = repository.config::<RedisConfig>().unwrap();
    assert!(!config.replica.lazy_connections);
    let client = config.client_config().await.unwrap();
    assert!(config.build_pool(client).is_ok());

    let conflicting = ConfigLoader::testing()
        .with_override("redis.url", "redis-cluster://localhost:6379")
        .unwrap()
        .with_override("redis.replica.primary_fallback", false)
        .unwrap()
        .load()
        .unwrap();
    let message = conflicting
        .config::<RedisConfig>()
        .err()
        .expect("ignoring reconnection errors without primary fallback must fail")
        .to_string();
    assert!(message.contains("primary_fallback"), "{message}");
}

#[tokio::test]
async fn a_cancelled_probe_connect_aborts_the_router_task() {
    use tokio::io::AsyncReadExt;
    let silent = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("redis://127.0.0.1:{}", silent.local_addr().unwrap().port());
    let repository = ConfigLoader::testing()
        .with_override("redis.url", url)
        .unwrap()
        .load()
        .unwrap();
    let config = repository.config::<RedisConfig>().unwrap();
    let client = config.client_config().await.unwrap();
    let connect = crate::redis::plugin::health::ProbeClient::connect(&config, client);
    let (mut socket, _) = tokio::select! {
        accepted = silent.accept() => accepted.unwrap(),
        _ = connect => panic!("a server that never answers PING must not complete the probe connection"),
    };
    let mut buffer = [0u8; 256];
    let closed = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        while matches!(socket.read(&mut buffer).await, Ok(read) if read > 0) {}
    })
    .await;
    assert!(
        closed.is_ok(),
        "the probe router task kept its connection open after ready was cancelled"
    );
}

#[test]
fn cluster_urls_reject_nonzero_database_without_echoing_credentials() {
    for valid in [
        "redis-cluster://localhost:30001?node=localhost:30002",
        "redis-cluster://localhost:30001/0?node=localhost:30002",
        "valkey-cluster://localhost:30001/",
    ] {
        let repository = ConfigLoader::testing()
            .with_override("redis.url", valid)
            .unwrap()
            .load()
            .unwrap();
        assert!(repository.config::<RedisConfig>().is_ok(), "{valid}");
    }

    for invalid in [
        "redis-cluster://alice:super-secret@localhost:30001/1",
        "valkey-cluster://:super-secret@localhost:30001/2?node=localhost:30002",
    ] {
        let repository = ConfigLoader::testing()
            .with_override("redis.url", invalid)
            .unwrap()
            .load()
            .unwrap();
        let message = repository
            .config::<RedisConfig>()
            .err()
            .expect("non-zero cluster DB must be rejected")
            .to_string();
        assert!(message.contains("non-zero database"), "{message}");
        assert!(!message.contains("super-secret"), "{message}");
    }
}
