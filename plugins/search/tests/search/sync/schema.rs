use crate::sync::fixture::{Fixture, Item};
use kxed_plugin_seaorm::sea_orm::{ConnectionTrait, DbBackend, TransactionTrait};
use kxed_plugin_search::sync;
use kxed_plugin_search::Searchable;
use std::time::Duration;

/// 结构已完整时 migrate 只读目录：业务事务持有 outbox 写锁期间启动的进程不排队、不阻塞写入。
pub async fn migrate_skips_ddl_while_writers_hold_the_outbox(fixture: &Fixture) {
    let writer = fixture.db.begin().await.unwrap();
    fixture
        .search
        .record_change(&writer, Item::INDEX, "1")
        .await
        .unwrap();
    let migrated = tokio::time::timeout(Duration::from_secs(3), sync::migrate(&fixture.db)).await;
    assert!(matches!(migrated, Ok(Ok(()))), "{migrated:?}");
    writer.rollback().await.unwrap();
}

/// PostgreSQL 上缺索引时迁移要执行 DDL；业务事务持有 outbox 锁时它在 `lock_timeout` 后失败，
/// 而不是无限排队。锁释放后再次迁移补齐结构。
pub async fn blocked_migration_fails_closed(fixture: &Fixture) {
    if fixture.db.get_database_backend() != DbBackend::Postgres {
        return;
    }
    fixture
        .db
        .execute_unprepared("DROP INDEX kxed_search_outbox_owner")
        .await
        .unwrap();
    let writer = fixture.db.begin().await.unwrap();
    fixture
        .search
        .record_change(&writer, Item::INDEX, "1")
        .await
        .unwrap();
    let migrated = tokio::time::timeout(Duration::from_secs(20), sync::migrate(&fixture.db))
        .await
        .expect("the migration must not wait for writers indefinitely");
    assert!(migrated.is_err(), "{migrated:?}");
    writer.rollback().await.unwrap();
    sync::migrate(&fixture.db).await.unwrap();
    let restored = fixture
        .db
        .query_one_raw(kxed_plugin_seaorm::sea_orm::Statement::from_string(
            DbBackend::Postgres,
            "SELECT to_regclass('kxed_search_outbox_owner') IS NOT NULL",
        ))
        .await
        .unwrap()
        .unwrap();
    assert!(restored.try_get_by_index::<bool>(0).unwrap());
}
