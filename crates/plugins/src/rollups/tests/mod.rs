#[cfg(feature = "seaorm-sqlite")]
mod audit_engine;
#[cfg(feature = "seaorm-sqlite")]
mod audit_facts;
#[cfg(feature = "seaorm-sqlite")]
mod audit_support;
mod drain_surfaces;

use crate::rollups::{RollupsGuardMode, UnmarkedSourceWriteError, WatchedTableRule, WriteGuard};
use std::collections::BTreeSet;

/// INV-20 回归护栏：`run_tick_at` 强制 `cutoff >= last_cutoff`，传入早于已发布水位线的刻度不会使 `published_at` 倒退。
#[cfg(feature = "seaorm-sqlite")]
#[tokio::test]
async fn inv20_run_tick_at_never_regresses_published_watermark() {
    use crate::rollups::{
        RollupClock, RollupEngine, RollupStore, RollupsConfig, SnapshotBackend, SystemRollupClock,
        sub_duration,
    };
    use sea_orm::Database;
    use sea_orm_migration::SchemaManager;
    use std::sync::Arc;
    use std::time::Duration;

    let db = Arc::new(Database::connect("sqlite::memory:").await.unwrap());
    let config = RollupsConfig::default();
    let store = RollupStore::new(db, &config.table_prefix).unwrap();
    let manager = SchemaManager::new(store.db());
    for migration in RollupStore::migrations(&config.table_prefix) {
        migration.up(&manager).await.unwrap();
    }
    let engine = RollupEngine::new(store.clone(), config, SnapshotBackend::new(false));

    let now = SystemRollupClock.now();
    let mut expected = None;
    for seconds in [60, 120, 60, 1, 2, 3, 55, 0, 600, 0] {
        let time = sub_duration(now, Duration::from_secs(seconds));
        let tick = engine.run_tick_at(time).await.unwrap();
        expected = expected.max(Some(time));
        assert_eq!(tick.published_at, expected);
        assert_eq!(store.published_cutoff().await.unwrap(), expected);
    }
}

/// INV-21 回归护栏：`WriteGuard` 在 `Enforce` 模式下剥离前导注释与 CTE 前缀，阻断经注释或 `WITH` 发起的未打标写操作。
#[test]
fn inv21_write_guard_blocks_leading_comment_and_cte_mutations() {
    let guard = WriteGuard::new(RollupsGuardMode::Enforce);
    guard.register_rule(WatchedTableRule {
        rollup: "daily_sales".to_owned(),
        table: "orders".to_owned(),
        cursor_column: Some("updated_at".to_owned()),
        watched_columns: vec!["bucket_day".to_owned()],
    });
    let empty_marks = BTreeSet::new();

    for comment in ["", "/* bulk */ ", "-- hotfix\n", "  \n/* a */ -- b\n"] {
        for cte in [
            "",
            "WITH a AS (SELECT 1) ",
            "WITH a AS (SELECT 1), b AS (SELECT 2) ",
        ] {
            for command in ["UPDATE", "update", "Update"] {
                let sql = format!("{comment}{cte}{command} orders SET amount = 10 WHERE id = 1");
                assert!(
                    matches!(
                        guard.check_sql_with_marks(&sql, &empty_marks),
                        Err(crate::rollups::RollupError::UnmarkedSourceWrite(
                            UnmarkedSourceWriteError::MissingCursorUpdate { .. }
                        ))
                    ),
                    "未刷游标列的 UPDATE 必须被拦截: {sql}"
                );
            }
        }
    }

    let cte_delete = guard.check_sql_with_marks(
        "WITH target AS (SELECT 1 AS id) DELETE FROM orders WHERE id IN (SELECT id FROM target)",
        &empty_marks,
    );
    assert!(matches!(
        cte_delete,
        Err(crate::rollups::RollupError::UnmarkedSourceWrite(
            UnmarkedSourceWriteError::MissingRollupMark { .. }
        ))
    ));

    let cte_select = guard.check_sql_with_marks(
        "WITH target AS (SELECT 1 AS id) SELECT * FROM orders WHERE id IN (SELECT id FROM target)",
        &empty_marks,
    );
    assert!(cte_select.is_ok(), "只读 CTE SELECT 必须放行");
}

#[cfg(feature = "seaorm-sqlite")]
#[tokio::test]
async fn custom_rollup_ledger_store_and_custom_tables_via_plugin() {
    use crate::rollups::{
        AppCtxRollups, DoneDays, MarkRow, RollupClock, RollupError, RollupLedgerStore, RollupStore,
        RollupTables, RollupWriteLock, RollupsPlugin, SystemRollupClock, WindowRow, sub_duration,
    };
    use crate::seaorm::{MigrationLock, SeaOrmPlugin};
    use kxed_core::testing::PluginHarness;
    use sea_orm::prelude::DateTimeUtc;
    use sea_orm::{Database, DatabaseConnection, DatabaseTransaction};
    use sea_orm_migration::{MigrationTrait, MigratorTrait, SchemaManager};
    use std::collections::BTreeMap;
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    struct MemoryLedgerStore {
        db: Arc<DatabaseConnection>,
        windows: Mutex<BTreeMap<String, WindowRow>>,
        marks: Mutex<Vec<MarkRow>>,
        lock: RollupWriteLock,
        done_days: DoneDays,
    }

    #[async_trait::async_trait]
    impl RollupLedgerStore for MemoryLedgerStore {
        fn db(&self) -> &DatabaseConnection {
            &self.db
        }

        fn db_arc(&self) -> Arc<DatabaseConnection> {
            self.db.clone()
        }

        fn write_lock(&self) -> &RollupWriteLock {
            &self.lock
        }

        fn done_days(&self) -> &DoneDays {
            &self.done_days
        }

        async fn check_tables(&self) -> Result<(), RollupError> {
            Ok(())
        }

        async fn window_row(&self, rollup: &str) -> Result<Option<WindowRow>, RollupError> {
            Ok(self.windows.lock().unwrap().get(rollup).cloned())
        }

        async fn window_row_within_tx(
            &self,
            _txn: &DatabaseTransaction,
            rollup: &str,
        ) -> Result<Option<WindowRow>, RollupError> {
            self.window_row(rollup).await
        }

        async fn all_window_rows(&self) -> Result<BTreeMap<String, WindowRow>, RollupError> {
            Ok(self.windows.lock().unwrap().clone())
        }

        async fn upsert_window(&self, row: &WindowRow) -> Result<(), RollupError> {
            self.windows
                .lock()
                .unwrap()
                .insert(row.rollup.clone(), row.clone());
            Ok(())
        }

        async fn upsert_window_within_tx(
            &self,
            _txn: &DatabaseTransaction,
            row: &WindowRow,
        ) -> Result<(), RollupError> {
            self.upsert_window(row).await
        }

        async fn mark_within_tx(
            &self,
            _txn: &DatabaseTransaction,
            rollup: &str,
            slice_json: &str,
            created_at: DateTimeUtc,
        ) -> Result<(), RollupError> {
            let mut marks = self.marks.lock().unwrap();
            let id = marks.len() as i64 + 1;
            marks.push(MarkRow {
                id,
                rollup: rollup.to_owned(),
                slice_json: slice_json.to_owned(),
                created_at,
            });
            Ok(())
        }

        async fn load_marks_within_tx(
            &self,
            _txn: &DatabaseTransaction,
            rollup: &str,
            since: Option<DateTimeUtc>,
            until: DateTimeUtc,
        ) -> Result<Vec<MarkRow>, RollupError> {
            let marks = self.marks.lock().unwrap();
            Ok(marks
                .iter()
                .filter(|m| {
                    m.rollup == rollup
                        && m.created_at < until
                        && since.is_none_or(|lower| m.created_at >= lower)
                })
                .cloned()
                .collect())
        }

        async fn prune_marks_before(&self, before: DateTimeUtc) -> Result<u64, RollupError> {
            let mut marks = self.marks.lock().unwrap();
            let before_len = marks.len();
            marks.retain(|m| m.created_at >= before);
            Ok((before_len - marks.len()) as u64)
        }
    }

    // 1. 自定义 RollupLedgerStore 注入 RollupsPlugin，无需建 SQL 账本表即可推进水位线。
    let mem_db = Arc::new(Database::connect("sqlite::memory:").await.unwrap());
    let custom_store = Arc::new(MemoryLedgerStore {
        db: mem_db,
        windows: Mutex::new(BTreeMap::new()),
        marks: Mutex::new(Vec::new()),
        lock: RollupWriteLock::new("mem_"),
        done_days: DoneDays::new("mem_"),
    });
    let mut running = PluginHarness::new()
        .config_override("database.url", "sqlite::memory:")
        .config_override("rollups.scheduler_enabled", false)
        .plugin(SeaOrmPlugin::new())
        .plugin(RollupsPlugin::new().with_store(custom_store.clone()))
        .boot()
        .await
        .expect("boot rollups with custom ledger store");
    let rollups = running.app().rollups().unwrap();
    let cutoff = sub_duration(SystemRollupClock.now(), Duration::from_secs(30));
    let tick = rollups.run_tick_at(cutoff).await.unwrap();
    assert_eq!(tick.published_at, Some(cutoff));
    assert_eq!(custom_store.published_cutoff().await.unwrap(), Some(cutoff));
    running.shutdown().await.unwrap();

    // 2. 自定义前缀与逐表覆写（RollupsPlugin::with_table_prefix / with_tables）。
    struct ExplicitMigrator;
    impl MigratorTrait for ExplicitMigrator {
        fn migrations() -> Vec<Box<dyn MigrationTrait>> {
            RollupStore::migrations_for(
                RollupTables::new("biz_rollup_win", "biz_rollup_mrk").unwrap(),
            )
            .unwrap()
        }
    }

    let mut running = PluginHarness::new()
        .config_override("database.url", "sqlite::memory:")
        .config_override("rollups.scheduler_enabled", false)
        .plugin(
            SeaOrmPlugin::new()
                .migrate::<ExplicitMigrator>(MigrationLock::new("kxed-rollups-explicit")),
        )
        .plugin(
            RollupsPlugin::new()
                .with_tables(RollupTables::new("biz_rollup_win", "biz_rollup_mrk").unwrap()),
        )
        .boot()
        .await
        .expect("boot rollups with explicit tables");
    let rollups = running.app().rollups().unwrap();
    let manager = SchemaManager::new(rollups.store().db());
    assert!(manager.has_table("biz_rollup_win").await.unwrap());
    assert!(manager.has_table("biz_rollup_mrk").await.unwrap());
    assert!(!manager.has_table("kxed_rollup_windows").await.unwrap());
    let tick = rollups.run_tick_at(cutoff).await.unwrap();
    assert_eq!(tick.published_at, Some(cutoff));
    running.shutdown().await.unwrap();

    struct PrefixedMigrator;
    impl MigratorTrait for PrefixedMigrator {
        fn migrations() -> Vec<Box<dyn MigrationTrait>> {
            RollupStore::migrations_for(RollupTables::with_prefix("tenant").unwrap()).unwrap()
        }
    }
    let mut running = PluginHarness::new()
        .config_override("database.url", "sqlite::memory:")
        .config_override("rollups.scheduler_enabled", false)
        .plugin(
            SeaOrmPlugin::new()
                .migrate::<PrefixedMigrator>(MigrationLock::new("kxed-rollups-prefix")),
        )
        .plugin(RollupsPlugin::new().with_table_prefix("tenant"))
        .boot()
        .await
        .expect("boot rollups with table prefix");
    let rollups = running.app().rollups().unwrap();
    let manager = SchemaManager::new(rollups.store().db());
    assert!(manager.has_table("tenant_rollup_windows").await.unwrap());
    assert!(manager.has_table("tenant_rollup_marks").await.unwrap());
    running.shutdown().await.unwrap();

    let invalid = PluginHarness::new()
        .config_override("database.url", "sqlite::memory:")
        .plugin(SeaOrmPlugin::new())
        .plugin(RollupsPlugin::new().with_table_prefix("1bad-prefix"))
        .boot()
        .await;
    assert!(invalid.is_err(), "invalid rollup table prefix must fail");
}

#[cfg(feature = "seaorm-sqlite")]
#[tokio::test]
async fn rollups_plugin_auto_publishes_sql_migrations_with_configured_prefix() {
    use crate::rollups::RollupsPlugin;
    use crate::seaorm::{MigrationLock, SeaOrmMigrations, SeaOrmPlugin};
    use kxed_core::testing::PluginHarness;
    use sea_orm::DatabaseConnection;
    use sea_orm_migration::SchemaManager;

    let mut running = PluginHarness::new()
        .config_override("database.url", "sqlite::memory:")
        .config_override("rollups.scheduler_enabled", false)
        .config_override("rollups.table_prefix", "auto_")
        .plugin(SeaOrmPlugin::new().with_auto_migrate(MigrationLock::new("kxed.test.rollups.auto")))
        .plugin(RollupsPlugin::new())
        .boot()
        .await
        .expect("RollupsPlugin auto-migration must create configured tables");
    let migrations = running.require_state::<SeaOrmMigrations>().unwrap();
    assert!(
        migrations
            .plugin_migration_names()
            .iter()
            .any(|name| name.contains("kxed_rollups_ledger_tables"))
    );
    let db = running.require_state::<DatabaseConnection>().unwrap();
    let manager = SchemaManager::new(db.as_ref());
    assert!(manager.has_table("auto_rollup_windows").await.unwrap());
    assert!(manager.has_table("auto_rollup_marks").await.unwrap());
    running.shutdown().await.unwrap();
}
