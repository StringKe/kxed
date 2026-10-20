use crate::entities::{order, tenant};
use crate::writes::{row, seed, stored};
use kxed_core::{AppErr, CallFailure, FailureClass, StatusCode};
use kxed_plugin_seaorm::sea_orm::{DatabaseConnection, DbBackend};

fn assert_conflict(error: AppErr) {
    assert_eq!(error.status(), StatusCode::CONFLICT);
    assert_eq!(error.code(), Some("database_unique_violation"));
    assert_eq!(error.class(), FailureClass::Settled);
    assert!(!error.may_have_executed());
}

fn is_mysql(db: &DatabaseConnection) -> bool {
    db.get_database_backend() == DbBackend::MySql
}

/// 主键冲突时 `on_conflict_do_nothing()` 跳过写入，`exec` 是 409 而不是 500。
/// MySQL 与 TiDB 的连接开着 `CLIENT_FOUND_ROWS`，冲突报 1 行，`exec` 察觉不到；按主键回读到别的租户的行时同样 409。
pub async fn skipped_inserts_are_settled_conflicts(db: &DatabaseConnection) {
    seed(db).await;
    let before = stored(db).await;
    let acme = tenant("acme");
    let skipped = |id: i64| {
        order::Entity::insert(&acme, order::draft(id, "again"))
            .unwrap()
            .on_conflict_do_nothing()
    };
    let own = skipped(1).exec(db).await;
    if is_mysql(db) {
        own.unwrap();
    } else {
        assert_conflict(own.unwrap_err());
        assert_conflict(skipped(2).exec_with_returning(db).await.unwrap_err());
    }
    assert_conflict(skipped(3).exec_with_returning(db).await.unwrap_err());

    let many = |ids: [i64; 2]| {
        let drafts = ids.map(|id| order::draft(id, "again"));
        order::Entity::insert_many(&acme, drafts)
            .unwrap()
            .on_conflict_do_nothing()
    };
    let all = many([1, 2]).exec(db).await;
    if is_mysql(db) {
        all.unwrap();
    } else {
        assert_conflict(all.unwrap_err());
    }
    assert_eq!(
        stored(db).await,
        before,
        "a skipped conflict writes nothing"
    );
    many([2, 5]).exec(db).await.unwrap();
    assert_eq!(stored(db).await.last(), Some(&row(5, "acme", "again")));
}

/// 冲突行属于别的租户时 DO UPDATE 不改写它，`exec` 与 `exec_with_returning` 是同一个 409。
pub async fn cross_tenant_upserts_are_settled_conflicts(db: &DatabaseConnection) {
    seed(db).await;
    let before = stored(db).await;
    let acme = tenant("acme");
    let upsert = |id: i64| {
        order::Entity::insert(&acme, order::draft(id, "taken"))
            .unwrap()
            .on_conflict_update([order::Column::Id], [order::Column::Title])
            .unwrap()
    };
    if is_mysql(db) {
        let error = upsert(3).exec(db).await.unwrap_err();
        assert_eq!(error.status(), StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(stored(db).await, before);
        return;
    }

    assert_conflict(upsert(3).exec(db).await.unwrap_err());
    assert_conflict(upsert(3).exec_with_returning(db).await.unwrap_err());
    let many = order::Entity::insert_many(&acme, [order::draft(3, "taken")])
        .unwrap()
        .on_conflict_update([order::Column::Id], [order::Column::Title])
        .unwrap();
    assert_conflict(many.exec(db).await.unwrap_err());
    assert_eq!(stored(db).await, before);
    let renamed = upsert(1).exec_with_returning(db).await.unwrap();
    assert_eq!((renamed.id, renamed.title.as_str()), (1, "taken"));
}
