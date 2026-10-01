use super::*;
use kxed_core::plugin::{PluginManager, PluginPhase};
use kxed_core::ConfigLoader;

async fn pool(config: &RedisConfig) -> fred::clients::Pool {
    config
        .build_pool(config.client_config().await.unwrap())
        .unwrap()
}

#[tokio::test]
async fn config_builds_the_requested_bounded_pool() {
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
    assert_eq!(pool(&config).await.size(), 11);
}

#[tokio::test]
async fn pool_detects_black_holed_connections_within_the_command_timeout() {
    use fred::interfaces::ClientLike;
    let repository = ConfigLoader::testing()
        .with_override("redis.url", "redis://localhost:6379")
        .unwrap()
        .with_override("redis.command_timeout_ms", 1_500)
        .unwrap()
        .load()
        .unwrap();
    let pool = pool(&repository.section::<RedisConfig>().unwrap()).await;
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
        .section::<RedisConfig>()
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

#[cfg(feature = "replicas")]
#[tokio::test]
async fn replica_read_preference_is_configurable_and_fails_closed_on_conflicts() {
    let repository = ConfigLoader::testing()
        .with_override("redis.url", "redis-cluster://localhost:6379")
        .unwrap()
        .with_override("redis.replica.lazy_connections", false)
        .unwrap()
        .load()
        .unwrap();
    let config = repository.section::<RedisConfig>().unwrap();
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
        .section::<RedisConfig>()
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
    let config = repository.section::<RedisConfig>().unwrap();
    let client = config.client_config().await.unwrap();
    let connect = crate::health::ProbeClient::connect(&config, client);
    let (mut socket, _) = tokio::select! {
        accepted = silent.accept() => accepted.unwrap(),
        _ = connect => panic!("a server that never answers PING must not complete the probe connection"),
    };
    let mut buffer = [0u8; 256];
    let closed = tokio::time::timeout(std::time::Duration::from_secs(2), async {
        while matches!(socket.read(&mut buffer).await, Ok(read) if read > 0) {}
    })
    .await;
    assert!(
        closed.is_ok(),
        "the probe router task kept its connection open after ready was cancelled"
    );
}
