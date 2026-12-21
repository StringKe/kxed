use super::support::{admission, Fixture};
use fred::interfaces::{ClientLike, LuaInterface};
use kxed_runtime::task::storage::{
    RedisTaskStore, RedisTaskStoreConfig, TaskStore, TaskStoreError,
};
use std::time::Duration;

#[test]
fn configuration_rejects_unsupported_schemes_and_redacts_credentials() {
    for url in [
        "redis://user:sentinel-password@/0",
        "postgres://user:sentinel-password@localhost/tasks",
        "redis-sentinel://user:sentinel-password@localhost:26379",
        "redis-cluster://user:sentinel-password@localhost:7001?node=invalid-node",
        "redis-cluster://user:sentinel-password@localhost:7001/1?node=localhost:7002",
    ] {
        let config = RedisTaskStoreConfig::default().with_url(url);
        let error = config.validate().unwrap_err().to_string();
        assert!(!error.contains("sentinel-password"));
        assert!(!error.contains(url));
    }
    for namespace in [
        "",
        "space name",
        "{cross-slot}",
        "ns%20tag",
        "a{b",
        "a}b",
        "\n",
    ] {
        assert_eq!(
            RedisTaskStoreConfig::default()
                .with_namespace(namespace)
                .validate(),
            Err(TaskStoreError::InvalidConfig(
                "namespace must be 1..=128 ASCII letters, digits or ._-"
            ))
        );
    }
    assert_eq!(
        RedisTaskStoreConfig::default()
            .with_connect_timeout(Duration::ZERO)
            .validate(),
        Err(TaskStoreError::InvalidConfig(
            "connect_timeout must be greater than 0 and at most 300s"
        ))
    );
    for valid_url in [
        "redis://127.0.0.1:6379/0",
        "valkey://127.0.0.1:6379/0",
        "redis-cluster://127.0.0.1:7001?node=127.0.0.1:7002",
        "valkey-cluster://127.0.0.1:7001?node=127.0.0.1:7002",
        "redis-sentinel://127.0.0.1:26379/0?sentinelServiceName=kxed&node=127.0.0.1:26380",
        "valkey-sentinel://127.0.0.1:26379/0?sentinelServiceName=kxed&sentinelPassword=secret",
    ] {
        assert!(
            RedisTaskStoreConfig::default()
                .with_url(valid_url)
                .validate()
                .is_ok(),
            "{valid_url}"
        );
    }
}

#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_REDIS_URL"]
async fn unsupported_namespace_format_fails_health_and_reconnect_without_replacing_data() {
    let fixture = Fixture::new().await;
    fixture.store.admit(admission()).await.unwrap();
    let _: String = fixture
        .client
        .eval(
            "return redis.call('SET', KEYS[1], '2')",
            vec![format!("{}:format", fixture.base())],
            Vec::<String>::new(),
        )
        .await
        .unwrap();
    assert_eq!(
        fixture.store.health().await,
        Err(TaskStoreError::CorruptRecord)
    );
    assert!(matches!(
        RedisTaskStore::connect(fixture.config.clone()).await,
        Err(TaskStoreError::CorruptRecord)
    ));
    fixture.close().await;
}

#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_REDIS_URL"]
async fn connection_ownership_closes_all_clients_and_closed_store_rejects_writes() {
    let fixture = Fixture::new().await;
    let info: String = fixture
        .client
        .info(Some(fred::types::InfoKind::Clients))
        .await
        .unwrap();
    let clients = count(&info);
    let store = fixture.reconnect().await;
    let connected: String = fixture
        .client
        .info(Some(fred::types::InfoKind::Clients))
        .await
        .unwrap();
    assert!(count(&connected) >= clients + 4);
    store.close().await.unwrap();
    assert_eq!(store.health().await, Err(TaskStoreError::Unavailable));
    assert!(matches!(
        store.admit(admission()).await,
        Err(TaskStoreError::CommitUnknown(_))
    ));
    let closed: String = fixture
        .client
        .info(Some(fred::types::InfoKind::Clients))
        .await
        .unwrap();
    assert_eq!(count(&closed), clients);
    fixture.close().await;
}

fn count(info: &str) -> usize {
    info.lines()
        .find_map(|line| line.strip_prefix("connected_clients:"))
        .unwrap()
        .parse()
        .unwrap()
}
