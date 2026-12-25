use super::*;
use fred::interfaces::ClientLike;
use fred::types::config::{Server, ServerConfig};

#[test]
fn plain_schemes_preserve_standalone_cluster_and_sentinel_topology() {
    for url in [
        "redis://127.0.0.1:6379/2",
        "valkey://127.0.0.1:6379/2",
        "REDIS://127.0.0.1:6379/2",
    ] {
        let config = RedisTaskStoreConfig::default().with_url(url);
        let (parsed, tls) = config.client_config().unwrap();
        assert!(!tls, "{url}");
        assert_eq!(parsed.database, Some(2), "{url}");
        assert!(
            matches!(parsed.server, ServerConfig::Centralized { .. }),
            "{url}"
        );
    }

    for url in [
        "redis-cluster://127.0.0.1:7001?node=127.0.0.1:7002&node=127.0.0.1:7003",
        "redis-cluster://127.0.0.1:7001/?node=127.0.0.1:7002&node=127.0.0.1:7003",
        "redis-cluster://127.0.0.1:7001/0?node=127.0.0.1:7002&node=127.0.0.1:7003",
        "valkey-cluster://127.0.0.1:7001/0?node=127.0.0.1:7002&node=127.0.0.1:7003",
        "VALKEY-CLUSTER://127.0.0.1:7001?node=127.0.0.1:7002&node=127.0.0.1:7003",
    ] {
        let config = RedisTaskStoreConfig::default().with_url(url);
        let (parsed, tls) = config.client_config().unwrap();
        assert!(!tls, "{url}");
        let ServerConfig::Clustered { hosts, .. } = parsed.server else {
            panic!("expected clustered server config for {url}");
        };
        assert!(hosts.contains(&Server::new("127.0.0.1", 7001)));
        assert!(hosts.contains(&Server::new("127.0.0.1", 7002)));
        assert!(hosts.contains(&Server::new("127.0.0.1", 7003)));
    }

    for url in [
        "redis-sentinel://:data-pass@127.0.0.1:26379/1?sentinelServiceName=mymaster&sentinelUsername=suser&sentinelPassword=spass&node=127.0.0.1:26380",
        "valkey-sentinel://:data-pass@127.0.0.1:26379/1?sentinelServiceName=mymaster&sentinelUsername=suser&sentinelPassword=spass&node=127.0.0.1:26380",
    ] {
        let config = RedisTaskStoreConfig::default().with_url(url);
        let (parsed, tls) = config.client_config().unwrap();
        assert!(!tls, "{url}");
        assert_eq!(parsed.database, Some(1), "{url}");
        assert_eq!(parsed.password.as_deref(), Some("data-pass"), "{url}");
        let ServerConfig::Sentinel {
            hosts,
            service_name,
            username,
            password,
        } = parsed.server
        else {
            panic!("expected sentinel server config for {url}");
        };
        assert_eq!(service_name, "mymaster");
        assert_eq!(username.as_deref(), Some("suser"));
        assert_eq!(password.as_deref(), Some("spass"));
        assert!(hosts.contains(&Server::new("127.0.0.1", 26379)));
        assert!(hosts.contains(&Server::new("127.0.0.1", 26380)));
    }
}

#[test]
fn cluster_schemes_reject_nonzero_database_without_echoing_credentials() {
    for url in [
        "redis-cluster://user:cluster-secret@127.0.0.1:7001/1?node=127.0.0.1:7002",
        "valkey-cluster://user:cluster-secret@127.0.0.1:7001/2",
        "redis-cluster://user:cluster-secret@127.0.0.1:7001/0/1",
        "redis-cluster://user:cluster-secret@127.0.0.1:7001/abc",
    ] {
        let config = RedisTaskStoreConfig::default().with_url(url);
        let err = config.validate().unwrap_err();
        assert_eq!(
            err,
            TaskStoreError::InvalidConfig(
                "redis cluster URLs do not support selecting a non-zero database"
            ),
            "{url}"
        );
        let message = err.to_string();
        assert!(!message.contains("cluster-secret"), "{message}");
        assert!(!message.contains("user:"), "{message}");
    }
    #[cfg(feature = "task-redis-tls")]
    for url in [
        "rediss-cluster://user:cluster-secret@127.0.0.1:7001/1",
        "valkeys-cluster://user:cluster-secret@127.0.0.1:7001/3?node=127.0.0.1:7002",
    ] {
        let config = RedisTaskStoreConfig::default().with_url(url);
        assert_eq!(
            config.validate().unwrap_err(),
            TaskStoreError::InvalidConfig(
                "redis cluster URLs do not support selecting a non-zero database"
            ),
            "{url}"
        );
    }
}

#[test]
fn unix_schemes_reject_empty_path_and_gate_missing_unix_feature() {
    for empty in ["redis+unix://", "redis+unix:///", "valkey+unix://localhost"] {
        let config = RedisTaskStoreConfig::default().with_url(empty);
        assert_eq!(
            config.client_config().unwrap_err(),
            TaskStoreError::InvalidConfig(connection_rules::URL_SYNTAX_RULE),
            "{empty}"
        );
    }
    for url in [
        "redis+unix:///tmp/redis.sock",
        "valkey+unix:///tmp/valkey.sock",
    ] {
        let config = RedisTaskStoreConfig::default().with_url(url);
        match config.client_config() {
            Ok((_, tls)) => assert!(!tls, "{url}"),
            Err(TaskStoreError::FeatureDisabled {
                feature,
                facade_feature,
            }) => {
                assert_eq!(feature, "redis-unix-sockets", "{url}");
                assert_eq!(facade_feature, "redis-unix-sockets", "{url}");
            }
            Err(other) => panic!("unexpected error for {url}: {other:?}"),
        }
    }
}

#[cfg(feature = "task-redis-tls")]
#[test]
fn tls_urls_parse_without_loading_roots() {
    for (url, expected_cluster, expected_sentinel) in [
        ("rediss://localhost:6380/0", false, false),
        ("valkeys://localhost:6380", false, false),
        (
            "rediss-cluster://localhost:7001?node=localhost:7002",
            true,
            false,
        ),
        (
            "valkeys-cluster://localhost:7001?node=localhost:7002",
            true,
            false,
        ),
        (
            "rediss-sentinel://localhost:26379?sentinelServiceName=mymaster",
            false,
            true,
        ),
        (
            "valkeys-sentinel://localhost:26379?sentinelServiceName=mymaster",
            false,
            true,
        ),
    ] {
        let config = RedisTaskStoreConfig {
            url: url.to_owned().into(),
            ..RedisTaskStoreConfig::default()
        };
        let (parsed, tls) = config.client_config().unwrap();
        assert!(tls, "{url}");
        assert!(parsed.tls.is_none(), "{url}");
        assert_eq!(parsed.server.is_clustered(), expected_cluster, "{url}");
        assert_eq!(parsed.server.is_sentinel(), expected_sentinel, "{url}");
    }
}

#[cfg(not(feature = "task-redis-tls"))]
#[test]
fn tls_urls_without_the_tls_feature_name_the_feature() {
    for url in [
        "rediss://localhost:6380/0",
        "valkeys://localhost:6380",
        "rediss-cluster://localhost:7001?node=localhost:7002",
        "valkeys-cluster://localhost:7001?node=localhost:7002",
        "rediss-sentinel://localhost:26379?sentinelServiceName=mymaster",
        "valkeys-sentinel://localhost:26379?sentinelServiceName=mymaster",
    ] {
        let config = RedisTaskStoreConfig {
            url: url.to_owned().into(),
            ..RedisTaskStoreConfig::default()
        };
        let error = config.client_config().unwrap_err();
        assert!(
            matches!(error, TaskStoreError::FeatureDisabled { .. }),
            "{url}"
        );
        assert!(error.to_string().contains("task-redis-tls"), "{error}");
    }
}

#[tokio::test]
async fn pool_detects_black_holed_connections_within_the_command_timeout() {
    let config = RedisTaskStoreConfig {
        connect_timeout: Duration::from_millis(900),
        ..RedisTaskStoreConfig::default()
    };
    let deadline = tokio::time::Instant::now() + config.startup_timeout;
    let pool = config.pool(deadline).await.unwrap();
    for client in pool.clients() {
        let connection = client.connection_config();
        assert_eq!(
            connection.unresponsive.max_timeout,
            Some(Duration::from_millis(900))
        );
        assert_eq!(connection.unresponsive.interval, Duration::from_millis(300));
        assert_eq!(connection.max_command_attempts, 1);
        assert!(
            connection
                .reconnect_errors
                .contains(&fred::types::config::ReconnectError::ReadOnly)
        );
        assert!(connection.tcp.keepalive.is_some());
        #[cfg(target_os = "linux")]
        assert_eq!(
            connection.tcp.user_timeout,
            Some(Duration::from_millis(900))
        );
    }
}
