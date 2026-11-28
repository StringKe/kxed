//! `#[tenant]` 实体上与 SeaORM 同名的默认写法都带租户：不带租户的调用编译失败（见 README 的 compile_fail 示例），这里证明带租户的同名写法只碰当前租户的行。

use crate::entities::{document, order, refusal, tenant, NOT_FOUND};
use kxed_core::{CallFailure, FailureClass, StatusCode};
use kxed_plugins::seaorm::lock_version::VERSION_CONFLICT;
use kxed_plugins::seaorm::sea_orm::{
    ActiveValue::Set, DatabaseConnection, DbErr, EntityTrait, IntoActiveModel, QueryOrder,
};
use kxed_plugins::seaorm::tenant::update_checked_in;

async fn owners(db: &DatabaseConnection) -> Vec<(i64, String)> {
    let rows = <order::Entity as EntityTrait>::find()
        .order_by_asc(order::Column::Id)
        .all(db)
        .await
        .unwrap();
    rows.into_iter()
        .map(|row| (row.id, row.tenant_id))
        .collect()
}

fn owned(rows: &[(i64, &str)]) -> Vec<(i64, String)> {
    rows.iter()
        .map(|(id, owner)| (*id, (*owner).to_owned()))
        .collect()
}

pub async fn active_model_writes_take_the_tenant(db: &DatabaseConnection) {
    let (acme, globex) = (tenant("acme"), tenant("globex"));
    let mut forged = order::draft(1, "first");
    forged.tenant_id = Set("globex".to_owned());
    let written = forged.insert(&acme, db).await.unwrap();
    assert_eq!(written.tenant_id, "acme");
    order::draft(2, "second").insert(&globex, db).await.unwrap();

    let mut renamed = written.clone().into_active_model();
    renamed.title = Set("renamed".to_owned());
    let saved = renamed.save(&acme, db).await.unwrap();
    assert_eq!(
        saved.title.unwrap(),
        "renamed",
        "a model with a key saves as an update"
    );

    let error = written.clone().delete(&globex, db).await.unwrap_err();
    assert_eq!(
        refusal(&error),
        NOT_FOUND,
        "a row of another tenant is not deleted"
    );
    let mut moved = written.clone().into_active_model();
    moved.title = Set("taken".to_owned());
    let error = moved.update(&globex, db).await.unwrap_err();
    assert_eq!(refusal(&error), NOT_FOUND);
    assert_eq!(owners(db).await, owned(&[(1, "acme"), (2, "globex")]));

    written.delete(&acme, db).await.unwrap();
    assert_eq!(owners(db).await, owned(&[(2, "globex")]));
}

pub async fn entity_builders_take_the_tenant(db: &DatabaseConnection) {
    let (acme, globex) = (tenant("acme"), tenant("globex"));
    order::Entity::insert(&acme, order::draft(1, "one"))
        .unwrap()
        .exec(db)
        .await
        .unwrap();
    let drafts = [order::draft(2, "two"), order::draft(3, "three")];
    order::Entity::insert_many(&globex, drafts)
        .unwrap()
        .exec(db)
        .await
        .unwrap();
    let expected = owned(&[(1, "acme"), (2, "globex"), (3, "globex")]);
    assert_eq!(owners(db).await, expected);

    let update = order::Entity::update(&acme, order::draft(2, "taken")).unwrap();
    let refused = update.exec(db).await.unwrap_err();
    assert!(matches!(refused, DbErr::RecordNotUpdated), "{refused:?}");
    let deleted = order::Entity::delete(&acme, order::draft(2, "two")).unwrap();
    assert_eq!(deleted.exec(db).await.unwrap().rows_affected, 0);
    let deleted = order::Entity::delete_by_id(&acme, 3_i64).unwrap();
    assert_eq!(deleted.exec(db).await.unwrap().rows_affected, 0);
    assert_eq!(owners(db).await, expected);

    let deleted = order::Entity::delete_by_id(&globex, 3_i64).unwrap();
    assert_eq!(deleted.exec(db).await.unwrap().rows_affected, 1);
}

/// 两份同版本副本先后提交：第一份写入并将版本加一，第二份返回 409；其他租户使用同一主键与版本同样返回 409，表单伪造的 `tenant_id` 既不让别的租户改到这一行，也不能把行挂到别的租户。
pub async fn stale_lock_versions_are_refused(db: &DatabaseConnection) {
    let (acme, globex) = (tenant("acme"), tenant("globex"));
    let created = document::draft(1).insert(&acme, db).await.unwrap();
    let (mut first, mut second) = (
        created.clone().into_active_model(),
        created.into_active_model(),
    );
    first.title = Set("first".to_owned());
    second.title = Set("second".to_owned());

    let saved = first.update_checked(&acme, db).await.unwrap();
    assert_eq!((saved.title.as_str(), saved.lock_version), ("first", 1));
    let error = second.update_checked(&acme, db).await.unwrap_err();
    assert_eq!(
        refusal(&error),
        (StatusCode::CONFLICT, Some(VERSION_CONFLICT))
    );

    let mut foreign = saved.clone().into_active_model();
    foreign.title = Set("taken".to_owned());
    foreign.tenant_id = Set("globex".to_owned());
    let error = foreign.update_checked(&globex, db).await.unwrap_err();
    assert_eq!(
        refusal(&error),
        (StatusCode::CONFLICT, Some(VERSION_CONFLICT))
    );

    let mut moved = saved.clone().into_active_model();
    moved.title = Set("moved".to_owned());
    moved.tenant_id = Set("globex".to_owned());
    let saved = moved.update_checked(&acme, db).await.unwrap();
    assert_eq!(
        (saved.tenant_id.as_str(), saved.lock_version),
        ("acme", 2),
        "the tenant column is written back to the current tenant"
    );

    let mut unversioned = document::draft(1);
    unversioned.lock_version = Default::default();
    let error = update_checked_in(&acme, db, unversioned).await.unwrap_err();
    assert_eq!(error.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(error.class(), FailureClass::Settled);

    let stored = document::Entity::find_by_id(&acme, 1_i64)
        .unwrap()
        .one(db)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(stored, saved);
}
