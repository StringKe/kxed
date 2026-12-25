use crate::support::EVENT_LIMIT;
use crate::sync::support::{Fixture, Item};
use kxed_plugins::seaorm::sea_orm::{ConnectionTrait, DbBackend, TransactionTrait};
use kxed_plugins::search::Searchable;
use kxed_plugins::search::sync;

/// 结构已完整时 migrate 只读目录：业务事务持有 outbox 写锁期间启动的进程不排队、不阻塞写入。
pub async fn migrate_skips_ddl_while_writers_hold_the_outbox(fixture: &Fixture) {
    let writer = fixture.db.begin().await.unwrap();
    fixture
        .search
        .record_change(&writer, Item::INDEX, "1")
        .await
        .unwrap();
    let migrated = tokio::time::timeout(EVENT_LIMIT, sync::migrate(&fixture.db)).await;
    assert!(matches!(migrated, Ok(Ok(()))), "{migrated:?}");
    writer.rollback().await.unwrap();
}

/// 已有表上删掉的索引在下次迁移时补建，MySQL 族的内联索引只在建表时生效，也要补。
pub async fn a_dropped_claim_index_is_rebuilt(fixture: &Fixture) {
    let writer = fixture.db.begin().await.unwrap();
    fixture
        .search
        .record_change(&writer, Item::INDEX, "1")
        .await
        .unwrap();
    writer.commit().await.unwrap();
    let drop = match fixture.db.get_database_backend() {
        DbBackend::MySql => "DROP INDEX kxed_search_outbox_claim ON kxed_search_outbox",
        _ => "DROP INDEX kxed_search_outbox_claim",
    };
    fixture.db.execute_unprepared(drop).await.unwrap();
    let missing = kxed_plugins::seaorm::schema_current(
        &fixture.db,
        &[] as &[&str],
        &["kxed_search_outbox_claim"],
    );
    assert!(!missing.await.unwrap());
    let mysql = fixture.db.get_database_backend() == DbBackend::MySql;
    if mysql {
        fixture
            .db
            .execute_unprepared(
                "CREATE INDEX kxed_search_outbox_claim ON kxed_search_dead_letter (failed_at)",
            )
            .await
            .unwrap();
    }
    tokio::try_join!(sync::migrate(&fixture.db), sync::migrate(&fixture.db)).unwrap();
    if mysql {
        fixture
            .db
            .execute_unprepared("DROP INDEX kxed_search_outbox_claim ON kxed_search_dead_letter")
            .await
            .unwrap();
    }
    let restored = kxed_plugins::seaorm::schema_current(
        &fixture.db,
        &[] as &[&str],
        &["kxed_search_outbox_claim"],
    );
    assert!(restored.await.unwrap());
    assert_eq!(
        fixture
            .search
            .sync_status(Item::INDEX)
            .await
            .unwrap()
            .pending,
        1
    );
}

/// PostgreSQL 上缺索引时迁移要执行 DDL；业务事务持有 outbox 锁时它在 `lock_timeout` 后失败，而不是无限排队。锁释放后再次迁移补齐结构。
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
    let migrated = tokio::time::timeout(EVENT_LIMIT, sync::migrate(&fixture.db))
        .await
        .expect("the migration must not wait for writers indefinitely");
    assert!(migrated.is_err(), "{migrated:?}");
    writer.rollback().await.unwrap();
    sync::migrate(&fixture.db).await.unwrap();
    let restored = fixture
        .db
        .query_one_raw(kxed_plugins::seaorm::sea_orm::Statement::from_string(
            DbBackend::Postgres,
            "SELECT to_regclass('kxed_search_outbox_owner') IS NOT NULL",
        ))
        .await
        .unwrap()
        .unwrap();
    assert!(restored.try_get_by_index::<bool>(0).unwrap());
}
