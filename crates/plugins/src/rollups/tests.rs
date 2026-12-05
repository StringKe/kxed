use crate::rollups::{RollupsGuardMode, UnmarkedSourceWriteError, WatchedTableRule, WriteGuard};
use std::collections::BTreeSet;

/// INV-20 回归护栏：`run_tick_at` 强制 `cutoff >= last_cutoff`，传入早于已发布水位线的刻度不会使 `published_at` 倒退。
#[cfg(feature = "seaorm-sqlite")]
#[tokio::test]
async fn inv20_run_tick_at_never_regresses_published_watermark() {
    use crate::rollups::{
        sub_duration, RollupClock, RollupEngine, RollupStore, RollupsConfig, SnapshotBackend,
        SystemRollupClock,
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
    let t1 = sub_duration(now, Duration::from_secs(120));
    let t2 = sub_duration(now, Duration::from_secs(60));

    let first = engine.run_tick_at(t2).await.unwrap();
    assert_eq!(first.published_at, Some(t2));
    assert_eq!(store.published_cutoff().await.unwrap(), Some(t2));

    let second = engine.run_tick_at(t1).await.unwrap();
    assert_eq!(
        second.published_at,
        Some(t2),
        "published_at 必须单调不降，不得倒退到更早的 t1"
    );
    assert_eq!(store.published_cutoff().await.unwrap(), Some(t2));
    assert!(second.published_at.unwrap() >= first.published_at.unwrap());
}

/// INV-21 回归护栏：`WriteGuard` 在 `Enforce` 模式下剥离前导注释与 CTE 前缀，阻断经注释或 `WITH` 发起的未打标写操作。
#[test]
fn inv21_write_guard_blocks_leading_comment_and_cte_mutations() {
    let guard = WriteGuard::new(RollupsGuardMode::Enforce);
    guard.register_rule(WatchedTableRule {
        rollup: "daily_sales".to_owned(),
        table: "orders".to_owned(),
        cursor_column: "updated_at".to_owned(),
        watched_columns: vec!["bucket_day".to_owned()],
    });
    let empty_marks = BTreeSet::new();

    for sql in [
        "UPDATE orders SET amount = 10 WHERE id = 1",
        "/* bulk */ UPDATE orders SET amount = 10 WHERE id = 1",
        "-- hotfix\nUPDATE orders SET amount = 10 WHERE id = 1",
        "WITH a AS (SELECT 1), b AS (SELECT 2) UPDATE orders SET amount = 10 WHERE id = 1",
    ] {
        let result = guard.check_sql_with_marks(sql, &empty_marks);
        assert!(
            matches!(
                result,
                Err(crate::rollups::RollupError::UnmarkedSourceWrite(
                    UnmarkedSourceWriteError::MissingCursorUpdate { .. }
                ))
            ),
            "未刷游标列的 UPDATE 必须被拦截: {sql}"
        );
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
