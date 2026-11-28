use crate::entities::{
    anonymous, invoice, ledger, order, refusal, request, tenant, TENANT_REQUIRED,
};
use kxed_core::StatusCode;
use kxed_plugins::seaorm::audit;
use kxed_plugins::seaorm::sea_orm::{
    ColumnTrait, DatabaseConnection, EntityTrait, PaginatorTrait, QueryFilter, QueryOrder,
};
use kxed_plugins::seaorm::tenant::{insert_in, TenantScoped, TenantSource};

async fn seed(db: &DatabaseConnection) {
    for (id, owner) in [(1, "acme"), (2, "acme"), (3, "globex")] {
        insert_in(&tenant(owner), db, order::draft(id, "seed"))
            .await
            .unwrap();
    }
}

async fn visible(db: &DatabaseConnection, source: &impl TenantSource) -> Vec<i64> {
    let rows = order::Entity::find(source)
        .unwrap()
        .order_by_asc(order::Column::Id)
        .all(db)
        .await
        .unwrap();
    rows.into_iter().map(|row| row.id).collect()
}

pub async fn tenants_do_not_see_each_other(db: &DatabaseConnection) {
    seed(db).await;
    assert_eq!(visible(db, &tenant("acme")).await, [1, 2]);
    assert_eq!(visible(db, &tenant("globex")).await, [3]);
    assert_eq!(visible(db, &tenant("initech")).await, [0_i64; 0]);

    let count = |owner: &'static str| async move {
        let scoped = order::Entity::scoped(&tenant(owner)).unwrap();
        scoped.count(db).await.unwrap()
    };
    assert_eq!((count("acme").await, count("globex").await), (2, 1));

    let foreign = order::Entity::scoped(&tenant("acme"))
        .unwrap()
        .filter(order::Column::Id.eq(3_i64))
        .one(db)
        .await
        .unwrap();
    assert_eq!(foreign, None, "a later filter narrows, it never widens");
    let by_key = order::Entity::find_by_id(&tenant("acme"), 3_i64)
        .unwrap()
        .one(db)
        .await
        .unwrap();
    assert_eq!(by_key, None, "a key of another tenant reads as missing");
    let unscoped = <order::Entity as EntityTrait>::find_by_id(3_i64)
        .one(db)
        .await
        .unwrap();
    assert_eq!(unscoped.map(|row| row.tenant_id), Some("globex".to_owned()));
}

/// handler 里传 `&ctx` 与后台代码传可信 `TenantId` 得到同一组行。
pub async fn the_request_identity_scopes_like_a_trusted_tenant(db: &DatabaseConnection) {
    seed(db).await;
    assert_eq!(visible(db, &request(Some("acme"))).await, [1, 2]);
    assert_eq!(visible(db, &request(Some("globex"))).await, [3]);

    let written = insert_in(&request(Some("globex")), db, order::draft(4, "by request"))
        .await
        .unwrap();
    assert_eq!(written.tenant_id, "globex");
    assert_eq!(visible(db, &tenant("globex")).await, [3, 4]);
}

pub async fn requests_without_a_tenant_are_refused_before_any_statement(db: &DatabaseConnection) {
    seed(db).await;
    let error = order::Entity::scoped(&anonymous()).unwrap_err();
    assert_eq!(
        refusal(&error),
        (StatusCode::UNAUTHORIZED, Some("unauthorized"))
    );
    let error = order::Entity::scoped(&request(None)).unwrap_err();
    assert_eq!(refusal(&error), TENANT_REQUIRED);
    let error = order::Entity::tenant_condition(&request(None)).unwrap_err();
    assert_eq!(refusal(&error), TENANT_REQUIRED);

    let error = insert_in(&request(None), db, order::draft(9, "orphan"))
        .await
        .unwrap_err();
    assert_eq!(refusal(&error), TENANT_REQUIRED);
    let stored = <order::Entity as EntityTrait>::find_by_id(9_i64)
        .one(db)
        .await
        .unwrap();
    assert_eq!(stored, None, "a refused write sends no statement");
}

/// 整数租户列只认规范写法：`007` 在按字符串隔离的地方是另一个租户，不能落到租户 7 的行上。
pub async fn integer_tenant_columns_accept_only_the_canonical_form(db: &DatabaseConnection) {
    let seven = insert_in(&tenant("7"), db, invoice::draft(1))
        .await
        .unwrap();
    assert_eq!(seven.tenant_id, 7);
    insert_in(&tenant("8"), db, invoice::draft(2))
        .await
        .unwrap();

    let own = invoice::Entity::scoped(&request(Some("7")))
        .unwrap()
        .all(db)
        .await
        .unwrap();
    assert_eq!(own, [seven]);
    for alias in ["007", "+7", "7 ", "seven", "7.0"] {
        let error = invoice::Entity::scoped(&tenant(alias)).unwrap_err();
        assert_eq!(refusal(&error), TENANT_REQUIRED, "{alias:?}");
        let error = insert_in(&tenant(alias), db, invoice::draft(3))
            .await
            .unwrap_err();
        assert_eq!(refusal(&error), TENANT_REQUIRED, "{alias:?}");
    }
    let all = <invoice::Entity as EntityTrait>::find().count(db).await;
    assert_eq!(all.unwrap(), 2);
}

/// 审计实体的软删除与可见性查询接受同一个租户条件，另一个租户用同一主键删不到。
pub async fn tenant_conditions_compose_with_audit_queries(db: &DatabaseConnection) {
    let acme = tenant("acme");
    let globex = tenant("globex");
    for (id, owner) in [(1, &acme), (2, &acme), (3, &globex)] {
        let written = insert_in(owner, db, ledger::draft(id)).await.unwrap();
        assert_eq!(written.tenant_id, owner.as_str());
        assert_eq!(written.created_by_type, "system", "the audit stamp is kept");
        assert_eq!(written.deleted_at, None);
    }
    let first = ledger::Column::Id.eq(1_i64);

    let foreign = ledger::Entity::tenant_condition(&globex)
        .unwrap()
        .add(first.clone());
    let missed = audit::soft_delete::<ledger::Entity>(db, foreign)
        .await
        .unwrap();
    assert_eq!(missed.rows_affected, 0);

    let own = ledger::Entity::tenant_condition(&acme).unwrap().add(first);
    let deleted = audit::soft_delete::<ledger::Entity>(db, own).await.unwrap();
    assert_eq!(deleted.rows_affected, 1);

    let visible = |owner: &kxed_plugins::seaorm::tenant::TenantId| {
        let condition = ledger::Entity::tenant_condition(owner).unwrap();
        audit::find_visible::<ledger::Entity>()
            .filter(condition)
            .order_by_asc(ledger::Column::Id)
            .all(db)
    };
    let ids = |rows: Vec<ledger::Model>| rows.into_iter().map(|row| row.id).collect::<Vec<_>>();
    assert_eq!(ids(visible(&acme).await.unwrap()), [2]);
    assert_eq!(ids(visible(&globex).await.unwrap()), [3]);
    let removed = audit::find_deleted::<ledger::Entity>()
        .filter(ledger::Entity::tenant_condition(&acme).unwrap())
        .all(db)
        .await
        .unwrap();
    assert_eq!(ids(removed), [1]);
}
