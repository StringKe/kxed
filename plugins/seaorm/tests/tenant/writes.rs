use crate::conflicts::assert_refused;
use crate::entities::{ledger, order, refusal, tenant, NOT_FOUND};
use kxed_core::{CallFailure, FailureClass, StatusCode};
use kxed_plugin_seaorm::sea_orm::sea_query::Expr;
use kxed_plugin_seaorm::sea_orm::{
    ActiveValue::Set, ColumnTrait, DatabaseConnection, DbBackend, EntityTrait, IntoActiveModel,
    QueryFilter, QueryOrder, UpdateMany,
};
use kxed_plugin_seaorm::tenant::{delete_in, insert_in, update_in, update_many_in};
use std::sync::Arc;

pub(crate) async fn seed(db: &DatabaseConnection) {
    for (id, owner) in [(1, "acme"), (2, "acme"), (3, "globex")] {
        insert_in(&tenant(owner), db, order::draft(id, "seed"))
            .await
            .unwrap();
    }
}

/// 断言要看全部租户的行，按逃生口显式写 `EntityTrait::find`。
pub(crate) async fn stored(db: &DatabaseConnection) -> Vec<(i64, String, String)> {
    let rows = <order::Entity as EntityTrait>::find()
        .order_by_asc(order::Column::Id)
        .all(db)
        .await
        .unwrap();
    rows.into_iter()
        .map(|row| (row.id, row.tenant_id, row.title))
        .collect()
}

pub(crate) fn row(id: i64, owner: &str, title: &str) -> (i64, String, String) {
    (id, owner.to_owned(), title.to_owned())
}

/// 客户端能控制请求体里的每个字段，租户列的取值只能来自可信租户。
pub async fn insert_in_stamps_the_tenant_over_the_caller_value(db: &DatabaseConnection) {
    let mut draft = order::draft(1, "forged");
    draft.tenant_id = Set("globex".to_owned());
    let written = insert_in(&tenant("acme"), db, draft).await.unwrap();
    assert_eq!(written.tenant_id, "acme");
    assert_eq!(stored(db).await, [row(1, "acme", "forged")]);
}

pub async fn update_in_cannot_reach_rows_of_another_tenant(db: &DatabaseConnection) {
    seed(db).await;
    let before = stored(db).await;
    let foreign = <order::Entity as EntityTrait>::find_by_id(3_i64)
        .one(db)
        .await
        .unwrap()
        .unwrap();
    let mut change = foreign.into_active_model();
    change.title = Set("taken".to_owned());
    let error = update_in(&tenant("acme"), db, change).await.unwrap_err();
    assert_eq!(refusal(&error), NOT_FOUND);

    let mut missing = order::draft(404, "missing");
    missing.tenant_id = Set("acme".to_owned());
    let error = update_in(&tenant("acme"), db, missing).await.unwrap_err();
    assert_eq!(
        refusal(&error),
        NOT_FOUND,
        "a foreign row and a missing row are indistinguishable"
    );
    assert_eq!(stored(db).await, before);
}

/// 把租户列改成别的租户的更新照常生效，但租户列写回当前租户，行留在原处。
pub async fn update_in_cannot_move_a_row_out_of_its_tenant(db: &DatabaseConnection) {
    seed(db).await;
    let own = order::Entity::find_by_id(&tenant("acme"), 1_i64)
        .unwrap()
        .one(db)
        .await
        .unwrap()
        .unwrap();
    let mut change = own.into_active_model();
    change.title = Set("renamed".to_owned());
    change.tenant_id = Set("globex".to_owned());
    let updated = update_in(&tenant("acme"), db, change).await.unwrap();
    assert_eq!(
        (updated.tenant_id.as_str(), updated.title.as_str()),
        ("acme", "renamed")
    );
    assert_eq!(
        stored(db).await,
        [
            row(1, "acme", "renamed"),
            row(2, "acme", "seed"),
            row(3, "globex", "seed")
        ]
    );
}

pub async fn delete_in_removes_only_rows_of_the_tenant(db: &DatabaseConnection) {
    seed(db).await;
    let error = delete_in(&tenant("acme"), db, order::draft(3, "seed"))
        .await
        .unwrap_err();
    assert_eq!(refusal(&error), NOT_FOUND);
    assert_eq!(stored(db).await.len(), 3);

    delete_in(&tenant("acme"), db, order::draft(1, "seed"))
        .await
        .unwrap();
    assert_eq!(
        stored(db).await,
        [row(2, "acme", "seed"), row(3, "globex", "seed")]
    );
    let error = delete_in(&tenant("acme"), db, order::draft(1, "seed"))
        .await
        .unwrap_err();
    assert_eq!(refusal(&error), NOT_FOUND, "the row is already gone");
}

pub async fn bulk_updates_and_deletes_stay_inside_the_tenant(db: &DatabaseConnection) {
    seed(db).await;
    let acme = tenant("acme");
    let rename = |update: UpdateMany<order::Entity>| {
        update.col_expr(order::Column::Title, Expr::value("bulk"))
    };
    let renamed = order::Entity::update_many(&acme, rename)
        .unwrap()
        .exec(db)
        .await
        .unwrap();
    assert_eq!(renamed.rows_affected, 2);
    let returned = order::Entity::update_many(&acme, rename)
        .unwrap()
        .exec_with_returning(&Arc::new(db.clone()))
        .await;
    if db.get_database_backend() == DbBackend::MySql {
        assert_refused(returned.unwrap_err());
        // 赋一个不同的值：语句一旦发出就会改写这两行，下面的断言看到行没变才说明拒绝发生在发出语句之前。
        let retitle = |update: UpdateMany<order::Entity>| {
            update.col_expr(order::Column::Title, Expr::value("returned"))
        };
        let refused = order::Entity::update_many(&acme, retitle)
            .unwrap()
            .exec_with_returning(&Arc::new(db.clone()))
            .await;
        assert_refused(refused.unwrap_err());
    } else {
        let mut ids: Vec<i64> = returned.unwrap().iter().map(|model| model.id).collect();
        ids.sort_unstable();
        assert_eq!(ids, [1, 2], "only rows of the tenant are returned");
    }
    assert_eq!(
        stored(db).await,
        [
            row(1, "acme", "bulk"),
            row(2, "acme", "bulk"),
            row(3, "globex", "seed")
        ]
    );

    // 泛型代码从 `EntityTrait::update_many` 起步，经 `update_many_in` 得到同样的条件。
    let narrowed = <order::Entity as EntityTrait>::update_many()
        .col_expr(order::Column::Title, Expr::value("one"))
        .filter(order::Column::Id.is_in([2_i64, 3]));
    let one = update_many_in(&acme, narrowed)
        .unwrap()
        .exec(db)
        .await
        .unwrap();
    assert_eq!(one.rows_affected, 1, "the caller filter is intersected");

    let removed = order::Entity::delete_many(&acme)
        .unwrap()
        .exec(db)
        .await
        .unwrap();
    assert_eq!(removed.rows_affected, 2);
    assert_eq!(stored(db).await, [row(3, "globex", "seed")]);
}

/// 批量更新给租户列赋值会把整批行移走，语句不发出。
pub async fn bulk_updates_reject_tenant_column_assignments(db: &DatabaseConnection) {
    seed(db).await;
    let before = stored(db).await;
    let moving = |update: UpdateMany<order::Entity>| {
        update
            .col_expr(order::Column::Title, Expr::value("moved"))
            .col_expr(order::Column::TenantId, Expr::value("globex"))
    };
    let Err(error) = order::Entity::update_many(&tenant("acme"), moving) else {
        panic!("an assignment to the tenant column is refused");
    };
    assert_eq!(error.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(error.class(), FailureClass::Settled);
    assert!(!error.may_have_executed());
    assert_eq!(stored(db).await, before);
}

/// 主键全局唯一时，一个租户拿别的租户的主键做 upsert：DO UPDATE 带租户条件，别的租户的行不变。
/// MySQL 与 TiDB 的 ON DUPLICATE KEY UPDATE 带不了条件，执行时拒绝。
pub async fn upserts_do_not_rewrite_rows_of_another_tenant(db: &DatabaseConnection) {
    seed(db).await;
    let before = stored(db).await;
    let acme = tenant("acme");
    order::Entity::insert(&acme, order::draft(3, "taken"))
        .unwrap()
        .on_conflict_do_nothing()
        .exec_without_returning(db)
        .await
        .unwrap();
    assert_eq!(
        stored(db).await,
        before,
        "a skipped conflict writes nothing"
    );
    let upsert = |id: i64, title: &str| {
        order::Entity::insert(&acme, order::draft(id, title))
            .unwrap()
            .on_conflict_update([order::Column::Id], [order::Column::Title])
            .unwrap()
    };
    if db.get_database_backend() == DbBackend::MySql {
        let error = upsert(3, "taken")
            .exec_without_returning(db)
            .await
            .unwrap_err();
        assert_eq!(error.status(), StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(error.class(), FailureClass::Settled);
        assert!(!error.may_have_executed());
        assert_eq!(stored(db).await, before);
        return;
    }

    let written = upsert(3, "taken").exec_without_returning(db).await.unwrap();
    assert_eq!(written, 0, "the conflicting row belongs to globex");
    assert_eq!(stored(db).await, before);
    for (id, title) in [(1, "renamed"), (4, "new")] {
        let written = upsert(id, title).exec_without_returning(db).await.unwrap();
        assert_eq!(written, 1, "{id}");
    }
    assert_eq!(
        stored(db).await,
        [
            row(1, "acme", "renamed"),
            row(2, "acme", "seed"),
            row(3, "globex", "seed"),
            row(4, "acme", "new")
        ]
    );
}

/// upsert 更新租户列会把冲突行移到当前租户，构造时就拒绝，不发出语句。
pub async fn upserts_reject_tenant_column_updates(db: &DatabaseConnection) {
    seed(db).await;
    let before = stored(db).await;
    let columns = [order::Column::Title, order::Column::TenantId];
    let Err(error) = order::Entity::insert(&tenant("acme"), order::draft(3, "moved"))
        .unwrap()
        .on_conflict_update([order::Column::Id], columns)
    else {
        panic!("an update of the tenant column is refused");
    };
    assert_eq!(error.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(error.class(), FailureClass::Settled);
    assert!(!error.may_have_executed());
    let drafts = [order::draft(3, "moved")];
    let refused = order::Entity::insert_many(&tenant("acme"), drafts)
        .unwrap()
        .on_conflict_update([order::Column::Id], columns);
    assert!(refused.is_err());
    assert_eq!(stored(db).await, before);
}

/// 审计实体的物理删除被 `before_delete` 拒绝，带租户的删除也不绕过它。
pub async fn delete_in_keeps_the_audit_refusal(db: &DatabaseConnection) {
    let acme = tenant("acme");
    insert_in(&acme, db, ledger::draft(1)).await.unwrap();
    let error = delete_in(&acme, db, ledger::draft(1)).await.unwrap_err();
    assert_eq!(error.status(), StatusCode::INTERNAL_SERVER_ERROR);
    let kept = ledger::Entity::find_by_id(&acme, 1_i64)
        .unwrap()
        .one(db)
        .await
        .unwrap();
    assert_eq!(kept.map(|row| row.tenant_id), Some("acme".to_owned()));
}

/// 审计实体经 `update_in` 更新时只写 updated_*，租户与创建者都保持原值。
pub async fn update_in_keeps_the_audit_stamp_rules(db: &DatabaseConnection) {
    let acme = tenant("acme");
    let created = insert_in(&acme, db, ledger::draft(1)).await.unwrap();
    let mut change = created.clone().into_active_model();
    change.title = Set("posted".to_owned());
    change.created_by_type = Set("forged".to_owned());
    let updated = update_in(&acme, db, change).await.unwrap();
    assert_eq!(updated.title, "posted");
    assert_eq!(updated.tenant_id, "acme");
    assert_eq!(updated.created_by_type, created.created_by_type);
    assert_eq!(updated.created_at, created.created_at);

    let error = update_in(&tenant("globex"), db, updated.into_active_model())
        .await
        .unwrap_err();
    assert_eq!(refusal(&error), NOT_FOUND);
}
