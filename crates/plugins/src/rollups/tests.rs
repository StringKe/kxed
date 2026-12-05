use crate::rollups::{RollupsGuardMode, UnmarkedSourceWriteError, WatchedTableRule, WriteGuard};
use std::collections::BTreeSet;

/// INV-20 反例：`run_tick_at` 未约束 `cutoff >= last_cutoff`，传入早于已发布水位线的刻度会使全局 `published_at` 倒退。
#[cfg(feature = "seaorm-sqlite")]
#[tokio::test]
async fn inv20_poc_run_tick_at_regresses_published_watermark() {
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
        Some(t1),
        "反例复现：published_at 从 t2 倒退到更早的 t1"
    );
    assert_eq!(store.published_cutoff().await.unwrap(), Some(t1));
    assert!(second.published_at.unwrap() < first.published_at.unwrap());
}

/// INV-21 反例：`WriteGuard` 在 `Enforce` 模式下以 `starts_with("update"/"delete")` 解析 SQL，
/// 前置注释或 CTE 语法会令 `parse_mutation_sql` 返回 `None` 从而绕过写入护栏。
#[test]
fn inv21_poc_write_guard_bypassed_by_leading_comment_and_cte() {
    let guard = WriteGuard::new(RollupsGuardMode::Enforce);
    guard.register_rule(WatchedTableRule {
        rollup: "daily_sales".to_owned(),
        table: "orders".to_owned(),
        cursor_column: "updated_at".to_owned(),
        watched_columns: vec!["bucket_day".to_owned()],
    });
    let empty_marks = BTreeSet::new();

    let bare_update =
        guard.check_sql_with_marks("UPDATE orders SET amount = 10 WHERE id = 1", &empty_marks);
    assert!(matches!(
        bare_update,
        Err(crate::rollups::RollupError::UnmarkedSourceWrite(
            UnmarkedSourceWriteError::MissingCursorUpdate { .. }
        ))
    ));

    let commented_update = guard.check_sql_with_marks(
        "/* bulk */ UPDATE orders SET amount = 10 WHERE id = 1",
        &empty_marks,
    );
    assert!(
        commented_update.is_ok(),
        "反例复现：前置块注释绕过 WriteGuard::Enforce"
    );

    let cte_delete = guard.check_sql_with_marks(
        "WITH target AS (SELECT 1 AS id) DELETE FROM orders WHERE id IN (SELECT id FROM target)",
        &empty_marks,
    );
    assert!(
        cte_delete.is_ok(),
        "反例复现：CTE 前缀绕过 WriteGuard::Enforce 的硬删除拦截"
    );
}
