use crate::entities::{order, tenant};
use crate::writes::{row, seed, stored};
use kxed_core::{AppErr, CallFailure, FailureClass, StatusCode};
use kxed_plugin_seaorm::sea_orm::{DatabaseConnection, DbBackend};
use std::sync::Arc;

fn assert_conflict(error: AppErr) {
    assert_eq!(error.status(), StatusCode::CONFLICT);
    assert_eq!(error.code(), Some("database_unique_violation"));
    assert_eq!(error.class(), FailureClass::Settled);
    assert!(!error.may_have_executed());
}

pub(crate) fn assert_refused(error: AppErr) {
    assert_eq!(error.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(error.code(), Some("database_backend_unsupported"));
    assert_eq!(error.class(), FailureClass::Settled);
    assert!(!error.may_have_executed());
}

pub(crate) fn is_mysql(db: &DatabaseConnection) -> bool {
    db.get_database_backend() == DbBackend::MySql
}

/// 主键冲突时 `on_conflict_do_nothing()` 跳过写入，`exec` 是 409 而不是 500。MySQL 与 TiDB 的连接开着 `CLIENT_FOUND_ROWS`，
/// 冲突报 1 行，`exec` 与 `exec_without_returning` 察觉不到；那里没有 RETURNING，`exec_with_returning` 不发出语句。
pub async fn skipped_inserts_are_settled_conflicts(db: &DatabaseConnection) {
    seed(db).await;
    let before = stored(db).await;
    let acme = tenant("acme");
    let skipped = |id: i64| {
        order::Entity::insert(&acme, order::draft(id, "again"))
            .unwrap()
            .on_conflict_do_nothing()
    };
    let shared = Arc::new(db.clone());
    let own = skipped(1).exec(&shared).await;
    let counted = skipped(3).exec_without_returning(db).await.unwrap();
    assert_eq!(
        counted,
        u64::from(is_mysql(db)),
        "a skipped row counts 1 only under CLIENT_FOUND_ROWS"
    );
    if is_mysql(db) {
        own.unwrap();
        for id in [2, 3] {
            assert_refused(skipped(id).exec_with_returning(db).await.unwrap_err());
        }
    } else {
        assert_conflict(own.unwrap_err());
        for id in [2, 3] {
            assert_conflict(skipped(id).exec_with_returning(db).await.unwrap_err());
        }
    }

    let many = |ids: &[i64]| {
        let drafts = ids.iter().map(|&id| order::draft(id, "again"));
        order::Entity::insert_many(&acme, drafts)
            .unwrap()
            .on_conflict_do_nothing()
    };
    let all = many(&[1, 2]).exec(db).await;
    let all_returned = many(&[1, 2]).exec_with_returning(db).await.unwrap_err();
    let all_counted = many(&[1, 3]).exec_without_returning(db).await.unwrap();
    if is_mysql(db) {
        all.unwrap();
        assert_refused(all_returned);
        assert_eq!(all_counted, 2, "each skipped row counts 1");
    } else {
        assert_conflict(all.unwrap_err());
        assert_conflict(all_returned);
        assert_eq!(all_counted, 0);
    }
    assert_eq!(
        stored(db).await,
        before,
        "a skipped conflict writes nothing"
    );
    many(&[2, 5]).exec(db).await.unwrap();
    assert_eq!(stored(db).await.last(), Some(&row(5, "acme", "again")));
    if !is_mysql(db) {
        let written = many(&[2, 6]).exec_with_returning(db).await.unwrap();
        let ids: Vec<i64> = written.iter().map(|model| model.id).collect();
        assert_eq!(ids, [6], "only the inserted row is returned");
        return;
    }
    // 新 id 不冲突，语句一旦发出就会写入；库里没有这几行才说明拒绝发生在发出语句之前。
    let kept = stored(db).await;
    assert_refused(skipped(6).exec_with_returning(db).await.unwrap_err());
    assert_refused(many(&[7]).exec_with_returning(db).await.unwrap_err());
    let plain = order::Entity::insert_many(&acme, [order::draft(8, "plain")]).unwrap();
    assert_refused(plain.exec_with_returning(db).await.unwrap_err());
    assert_eq!(stored(db).await, kept, "a refused call sends no statement");
}

/// 冲突行属于别的租户时不改写它。PostgreSQL 与 SQLite 上 `exec` 与 `exec_with_returning` 是同一个 409；
/// MySQL 与 TiDB 上每列按冲突行的租户写回原值，跳过的行也报 1 行，`exec` 返回成功，`exec_with_returning` 不发出语句。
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
    let many = || {
        order::Entity::insert_many(&acme, [order::draft(3, "taken")])
            .unwrap()
            .on_conflict_update([order::Column::Id], [order::Column::Title])
            .unwrap()
    };
    if is_mysql(db) {
        upsert(3).exec(db).await.unwrap();
        many().exec(db).await.unwrap();
        assert_eq!(many().exec_without_returning(db).await.unwrap(), 1);
        assert_refused(upsert(3).exec_with_returning(db).await.unwrap_err());
        assert_refused(many().exec_with_returning(db).await.unwrap_err());
        assert_eq!(
            stored(db).await,
            before,
            "the row of globex keeps its title"
        );
        // 同一租户的冲突行照常更新：语句确实发出了，上面的行不变来自租户条件。
        upsert(1).exec(db).await.unwrap();
        assert_eq!(stored(db).await[0], row(1, "acme", "taken"));
        return;
    }

    assert_conflict(upsert(3).exec(db).await.unwrap_err());
    assert_conflict(upsert(3).exec_with_returning(db).await.unwrap_err());
    assert_conflict(many().exec(db).await.unwrap_err());
    assert_conflict(many().exec_with_returning(db).await.unwrap_err());
    assert_eq!(many().exec_without_returning(db).await.unwrap(), 0);
    assert_eq!(stored(db).await, before);
    let renamed = upsert(1).exec_with_returning(db).await.unwrap();
    assert_eq!((renamed.id, renamed.title.as_str()), (1, "taken"));
}
