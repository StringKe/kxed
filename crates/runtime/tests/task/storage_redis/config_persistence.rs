use super::server::Server;
use kxed_runtime::task::storage::{RedisTaskStore, RedisTaskStoreConfig, TaskStore};
use tracing::Level;

#[path = "../support/logs.rs"]
mod logs;

#[tokio::test]
#[ignore = "requires Docker and the local redis:8 image"]
async fn persistence_warnings_do_not_prevent_startup_or_repeat_during_health_checks() {
    let logs = logs::Logs::new("kxed_runtime::task::storage::redis::connection");
    let _scope = tracing::subscriber::set_default(logs.clone());
    kxed_core::testing::pin_callsite_interest();
    let cases: &[(&[&str], &[&str])] = &[
        (&[], &["aof_disabled", "appendfsync_not_always"]),
        (
            &["--appendonly", "yes", "--appendfsync", "everysec"],
            &["appendfsync_not_always"],
        ),
        (&["--appendonly", "yes", "--appendfsync", "always"], &[]),
        (&["--rename-command", "CONFIG", ""], &["aof_disabled"]),
    ];
    for (settings, expected) in cases {
        let server = Server::start("redis:8", settings);
        let config = RedisTaskStoreConfig::default()
            .with_url(server.url.clone())
            .with_namespace(format!("persistence-{}", uuid::Uuid::new_v4().simple()));
        let store = RedisTaskStore::connect(config).await.unwrap();
        let entries = logs.take();
        let reasons: Vec<_> = entries
            .iter()
            .map(|(level, fields)| {
                assert_eq!(*level, Level::WARN);
                assert!(fields["message"].contains("acknowledged Task commits and Cron cursors"));
                assert!(fields["message"].contains("REDIS.md section 持久化边界"));
                fields["reason"].as_str()
            })
            .collect();
        assert_eq!(reasons, *expected, "settings: {settings:?}");
        store.health().await.unwrap();
        assert!(logs.take().is_empty());
        store.close().await.unwrap();
    }
}
