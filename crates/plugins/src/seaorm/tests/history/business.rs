//! `audit::record` 业务审计记录、`update_many_recorded` 逐行变更记录与 `kxed_audit_log` 只追加触发器。

use super::{create, doc, editor, seed};
use crate::seaorm::audit::{self, SqlDialect, within_actor};
use sea_orm::sea_query::Expr;
use sea_orm::{
    ColumnTrait, ConnectionTrait, DatabaseConnection, DbErr, EntityTrait, TransactionTrait,
};
use serde_json::json;

async fn record_rolls_back_with_the_callers_transaction(db: &DatabaseConnection) {
    let rolled_back = db.begin().await.unwrap();
    audit::record(&rolled_back, "orders", "refund", json!({"order": 7}))
        .await
        .unwrap();
    rolled_back.rollback().await.unwrap();
    assert!(audit::records(db, "orders").await.unwrap().is_empty());

    let committed = db.begin().await.unwrap();
    let written = audit::record(&committed, "orders", "refund", json!({"order": 8}));
    within_actor(editor("46"), written).await.unwrap();
    committed.commit().await.unwrap();
    audit::record(db, "orders", "close", json!({"order": 8}))
        .await
        .unwrap();

    let entries = audit::records(db, "orders").await.unwrap();
    let actions: Vec<_> = entries.iter().map(|entry| entry.action.as_str()).collect();
    assert_eq!(actions, ["close", "refund"]);
    let refund = &entries[1];
    assert_eq!(
        (refund.kind.as_str(), refund.subject.as_str()),
        ("record", "orders")
    );
    assert_eq!(refund.changes, json!({"order": 8}));
    assert_eq!(
        (refund.actor_type.as_str(), refund.actor_id.as_deref()),
        ("admin", Some("46"))
    );
    assert_eq!(entries[0].actor_type, "system");
    assert!(audit::records(db, "invoices").await.unwrap().is_empty());
}

async fn record_rejects_names_outside_the_columns(db: &DatabaseConnection) {
    let long = "x".repeat(65);
    for (entity, action) in [
        ("", "refund"),
        (long.as_str(), "refund"),
        ("orders", ""),
        ("orders", &long[..33]),
    ] {
        let written = audit::record(db, entity, action, json!({})).await;
        assert!(matches!(written, Err(DbErr::Custom(_))), "{written:?}");
    }
    let lines = crate::seaorm::audit::history::row::Entity::find()
        .all(db)
        .await;
    assert!(lines.unwrap().is_empty());
}

async fn update_many_recorded_writes_one_line_per_changed_row(db: &DatabaseConnection) {
    for id in [1, 2, 3] {
        seed(db, id).await;
    }
    let update = <doc::Entity as EntityTrait>::update_many()
        .col_expr(doc::Column::Title, Expr::val("final"))
        .col_expr(doc::Column::Secret, Expr::val("s1"));
    let renamed =
        audit::update_many_recorded::<doc::Entity>(db, update, doc::Column::Id.is_in([1_i64, 2]));
    let result = within_actor(editor("47"), renamed).await.unwrap();
    assert_eq!(result.rows_affected, 2);

    for id in [1, 2] {
        let entries = audit::history::<doc::Entity>(db, id).await.unwrap();
        assert_eq!(entries.len(), 1, "{entries:?}");
        assert_eq!(entries[0].action, "update");
        assert_eq!(entries[0].actor_id.as_deref(), Some("47"));
        assert_eq!(
            entries[0].changes,
            json!({"before": {"title": "draft"}, "after": {"title": "final"}, "redacted": []})
        );
        let stored = doc::Entity::find_by_id(id).one(db).await.unwrap().unwrap();
        assert_eq!((stored.title.as_str(), stored.updated_by_id), ("final", 47));
    }
    assert!(
        audit::history::<doc::Entity>(db, 3)
            .await
            .unwrap()
            .is_empty()
    );

    let rotated =
        <doc::Entity as EntityTrait>::update_many().col_expr(doc::Column::Secret, Expr::val("s2"));
    audit::update_many_recorded::<doc::Entity>(db, rotated, doc::Column::Id.eq(3_i64))
        .await
        .unwrap();
    let entries = audit::history::<doc::Entity>(db, 3).await.unwrap();
    assert_eq!(entries[0].changes["redacted"], json!(["secret"]));
    assert!(!entries[0].changes.to_string().contains("s2"));

    let rekeyed =
        <doc::Entity as EntityTrait>::update_many().col_expr(doc::Column::Id, Expr::val(9_i64));
    let refused =
        audit::update_many_recorded::<doc::Entity>(db, rekeyed, doc::Column::Id.eq(3_i64)).await;
    assert!(matches!(refused, Err(DbErr::Custom(_))), "{refused:?}");
    assert!(doc::Entity::find_by_id(9).one(db).await.unwrap().is_none());
}

/// TiDB 没有触发器：安装失败并指向权限做法，PostgreSQL、MySQL 与 SQLite 上 UPDATE、DELETE 失败且行不变。
async fn the_log_rejects_updates_and_deletes(db: &DatabaseConnection) {
    let dialect = crate::seaorm::dialect(db).await.unwrap();
    let installed = audit::history::append_only::create(db, dialect).await;
    if dialect == SqlDialect::TiDb {
        assert!(matches!(installed, Err(DbErr::Custom(_))), "{installed:?}");
        return;
    }
    installed.unwrap();
    audit::history::append_only::create(db, dialect)
        .await
        .unwrap();
    audit::record(db, "orders", "refund", json!({"order": 9}))
        .await
        .unwrap();
    for statement in [
        "UPDATE kxed_audit_log SET action = 'forged'",
        "DELETE FROM kxed_audit_log",
    ] {
        let refused = db.execute_unprepared(statement).await;
        assert!(refused.is_err(), "{statement}");
    }
    if dialect == SqlDialect::Postgres {
        assert!(
            db.execute_unprepared("TRUNCATE kxed_audit_log")
                .await
                .is_err()
        );
    }
    let entries = audit::records(db, "orders").await.unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].action, "refund");

    audit::history::append_only::drop_triggers(db, dialect)
        .await
        .unwrap();
    db.execute_unprepared("DELETE FROM kxed_audit_log")
        .await
        .unwrap();
}

#[cfg(feature = "seaorm-sqlite")]
mod sqlite {
    use super::*;

    async fn memory() -> DatabaseConnection {
        let db = sea_orm::Database::connect("sqlite::memory:").await.unwrap();
        create(&db).await;
        db
    }

    #[tokio::test]
    async fn record_rolls_back_with_the_callers_transaction_on_sqlite() {
        record_rolls_back_with_the_callers_transaction(&memory().await).await;
    }

    #[tokio::test]
    async fn record_rejects_names_outside_the_columns_on_sqlite() {
        record_rejects_names_outside_the_columns(&memory().await).await;
    }

    #[tokio::test]
    async fn update_many_recorded_writes_one_line_per_changed_row_on_sqlite() {
        update_many_recorded_writes_one_line_per_changed_row(&memory().await).await;
    }

    #[tokio::test]
    async fn batch_update_and_soft_delete_chunk_beyond_64_rows_on_sqlite() {
        let db = memory().await;
        let total: i64 = 130;
        for id in 1..=total {
            seed(&db, id).await;
        }
        within_actor(editor("42"), async {
            let update = <doc::Entity as EntityTrait>::update_many()
                .col_expr(doc::Column::Title, Expr::val("v2"));
            let changed =
                audit::update_many_recorded::<doc::Entity>(&db, update, doc::Column::Id.gt(0))
                    .await
                    .unwrap();
            assert_eq!(changed.rows_affected, total as u64);
            let deleted = audit::soft_delete::<doc::Entity>(&db, doc::Column::Id.gt(0))
                .await
                .unwrap();
            assert_eq!(deleted.rows_affected, total as u64);
        })
        .await;
        let first_history = audit::history::<doc::Entity>(&db, 1_i64).await.unwrap();
        assert_eq!(first_history.len(), 2);
        assert_eq!(first_history[0].action, "delete");
        assert_eq!(first_history[1].action, "update");
        let last_history = audit::history::<doc::Entity>(&db, total).await.unwrap();
        assert_eq!(last_history.len(), 2);
        assert_eq!(last_history[0].action, "delete");
        assert_eq!(last_history[1].action, "update");
    }

    #[tokio::test]
    async fn the_log_rejects_updates_and_deletes_on_sqlite() {
        the_log_rejects_updates_and_deletes(&memory().await).await;
    }

    #[cfg(feature = "seaorm-migration")]
    #[tokio::test]
    async fn append_only_migrations_install_and_remove_the_triggers() {
        use sea_orm_migration::SchemaManager;
        let db = sea_orm::Database::connect("sqlite::memory:").await.unwrap();
        let manager = SchemaManager::new(&db);
        let migrations = audit::history_migrations()
            .into_iter()
            .chain(audit::append_only_migrations());
        let migrations: Vec<_> = migrations.collect();
        for migration in &migrations {
            migration.up(&manager).await.unwrap();
        }
        audit::record(&db, "orders", "refund", json!({}))
            .await
            .unwrap();
        assert!(
            db.execute_unprepared("DELETE FROM kxed_audit_log")
                .await
                .is_err()
        );
        migrations.last().unwrap().down(&manager).await.unwrap();
        assert!(manager.has_table("kxed_audit_log").await.unwrap());
        db.execute_unprepared("DELETE FROM kxed_audit_log")
            .await
            .unwrap();
    }
}

/// 真实库上与同组审计日志场景共用测试表，由 `shared_database_history_contract` 顺序调用。
#[cfg(any(feature = "seaorm-postgres", feature = "seaorm-mysql"))]
pub(super) async fn shared_database_contract(db: &DatabaseConnection) {
    create(db).await;
    record_rolls_back_with_the_callers_transaction(db).await;
    create(db).await;
    record_rejects_names_outside_the_columns(db).await;
    create(db).await;
    update_many_recorded_writes_one_line_per_changed_row(db).await;
    create(db).await;
    the_log_rejects_updates_and_deletes(db).await;
}
