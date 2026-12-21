use crate::seaorm::sea_orm::{ConnectionTrait, Database, DbBackend, Statement};
use crate::search::SearchConfig;
use kxed_core::testing::EVENT_LIMIT;
use kxed_core::ConfigLoader;
use std::time::Duration;

/// 被撤销的查询让 SQLite worker 继续执行，SQLx 自带的归还 ping 排在它后面；归还检查在 acquire 期限处放弃这条连接，池名额让给新连接，而不是等慢查询结束。
#[tokio::test]
async fn a_cancelled_analytics_query_releases_its_pool_slot_within_the_bound() {
    let config = ConfigLoader::testing()
        .with_override("search.analytics.url", "sqlite::memory:")
        .unwrap()
        .with_override("search.analytics.max_connections", 1)
        .unwrap()
        .with_override("search.analytics.acquire_timeout", "300ms")
        .unwrap()
        .load()
        .unwrap()
        .config::<SearchConfig>()
        .unwrap();
    let analytics = Database::connect(config.analytics_connect_options().unwrap())
        .await
        .unwrap();
    let statement = |sql: &str| Statement::from_string(DbBackend::Sqlite, sql);
    analytics
        .query_one_raw(statement("SELECT 1"))
        .await
        .unwrap();
    let slow = statement(
        "WITH RECURSIVE n(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM n WHERE x < 50000000) SELECT COUNT(*) FROM n",
    );
    let cancel_after = Duration::from_millis(100);
    let cancelled = tokio::time::timeout(cancel_after, analytics.query_one_raw(slow)).await;
    assert!(cancelled.is_err(), "the slow query must still be running");
    // 慢查询结束后归还检查会通过、连接回到空闲队列；池里一条连接都不剩只能是归还检查到期硬关闭。
    let pool = analytics.get_sqlite_connection_pool();
    tokio::time::timeout(EVENT_LIMIT, async {
        while pool.size() > 0 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the release check must give up on the connection held by the cancelled query");
    analytics
        .query_one_raw(statement("SELECT 1"))
        .await
        .expect("the pool slot held by the cancelled query must be released");
}

#[tokio::test]
async fn leased_analytics_connection_leaves_time_for_shutdown_without_failing() {
    use kxed_core::plugin::{Plugin, PluginResult, PluginStop};
    use kxed_core::testing::PluginHarness;
    use std::sync::Arc;

    struct Closing(super::SearchPlugin);

    impl Plugin for Closing {
        async fn shutdown(&mut self, ctx: PluginStop) -> PluginResult {
            self.0.shutdown(ctx.clone()).await?;
            assert!(self.0.analytics.is_none());
            assert!(!ctx.remaining().is_zero());
            self.0.shutdown(ctx).await
        }
    }

    for seconds in [1, 3, 8] {
        let db = Arc::new(Database::connect("sqlite::memory:").await.unwrap());
        let pool = db.get_sqlite_connection_pool();
        let held = pool.acquire().await.unwrap();
        let plugin = super::SearchPlugin {
            analytics: Some(db.clone()),
            ..Default::default()
        };
        let window = Duration::from_secs(seconds);
        let mut app = PluginHarness::new()
            .config_override("search.analytics.acquire_timeout", "40ms")
            .plugin(Closing(plugin))
            .shutdown_timeout(window)
            .boot()
            .await
            .unwrap();

        app.shutdown().await.unwrap();
        assert!(pool.is_closed());
        drop(held);
    }
}

#[cfg(feature = "seaorm-sqlite")]
#[tokio::test]
async fn command_process_skips_search_sync_ddl_in_start() {
    use crate::seaorm::SeaOrmPlugin;
    use crate::search::sync::SyncRegistry;
    use crate::search::SearchPlugin;
    use kxed_core::command::CommandProcess;
    use kxed_core::plugin::{Plugin, ProcessLocalProbe};
    use kxed_core::testing::PluginHarness;

    let probe = ProcessLocalProbe::new(ConfigLoader::testing().load().unwrap(), Vec::new());
    <SearchPlugin as Plugin>::check_type_config(&probe).unwrap();

    let mut running = PluginHarness::new()
        .config_override("database.url", "sqlite::memory:")
        .config_override("search.engine", "memory")
        .config_override("search.sync.enabled", true)
        .state(CommandProcess)
        .plugin(SeaOrmPlugin::new())
        .plugin(
            SearchPlugin::new()
                .with_sync(SyncRegistry::new())
                .with_table_prefix("cmd_probe"),
        )
        .boot()
        .await
        .expect("CommandProcess boot must succeed without executing search sync DDL");

    let db = running
        .app()
        .require_state::<crate::seaorm::sea_orm::DatabaseConnection>()
        .unwrap();
    assert!(
        db.execute_unprepared("SELECT 1 FROM cmd_probe_search_outbox LIMIT 1")
            .await
            .is_err(),
        "CommandProcess start() must not create search sync tables"
    );
    running.shutdown().await.unwrap();
}
