use super::*;
use crate::fly::ResourceErrorKind;
use crate::sdui::{TableGroup, TableQuery, TableSort};
use sea_orm::{ColumnTrait, Condition, EntityTrait, QueryFilter};
use std::error::Error;

pub(super) async fn crud_and_query(db: &DatabaseConnection) {
    for columns in [
        vec![ColumnRule::new(note::Column::Id).writable()],
        vec![
            ColumnRule::new(note::Column::Score),
            ColumnRule::new(note::Column::Score),
        ],
    ] {
        assert!(
            SeaOrmStore::<note::Entity>::new(
                db.clone(),
                columns,
                |_| async { Ok(DataScope::global()) },
                |_| json!({})
            )
            .is_err()
        );
    }
    let store = notes(db.clone(), Arc::new(AtomicBool::new(true)));
    let alpha = viewer("alpha");
    let beta = viewer("beta");
    let first = store.create(&alpha, &json!({"displayName":"100%_real", "score":10, "tenantId":"beta", "secret":"injected", "id":900})).await.unwrap();
    let second = store
        .create(&alpha, &json!({"displayName":"Second", "score":20}))
        .await
        .unwrap();
    let foreign = store
        .create(&beta, &json!({"displayName":"Private beta", "score":99}))
        .await
        .unwrap();
    assert_ne!(first.0, 900);
    let record = store.find(&alpha, first.0).await.unwrap().unwrap();
    assert_eq!(record.tenant_id, "alpha");
    assert_eq!(record.secret, "server-only");
    assert_eq!(record_key::<note::Entity>(&record), first);
    assert!(store.find(&alpha, foreign.0).await.unwrap().is_none());
    assert!(
        store
            .update(&alpha, foreign.0, &json!({"displayName":"stolen"}))
            .await
            .is_err()
    );
    assert!(store.delete(&alpha, foreign.0).await.is_err());
    store
        .update(
            &alpha,
            first.0,
            &json!({"score":11, "tenantId":"beta", "secret":"changed", "id":foreign.0}),
        )
        .await
        .unwrap();
    let record = store.find(&alpha, first.0).await.unwrap().unwrap();
    assert_eq!(record.display_name, "100%_real");
    assert_eq!(record.score, 11);
    assert_eq!(record.tenant_id, "alpha");
    assert_eq!(record.secret, "server-only");
    store
        .update(&alpha, first.0, &json!({"score":11}))
        .await
        .unwrap();
    store
        .update(&alpha, first.0, &json!({"secret":"discard"}))
        .await
        .unwrap();
    for (data, creating) in [(json!({"score":"eleven"}), false), (json!(["x"]), true)] {
        let refused = if creating {
            store.create(&alpha, &data).await.unwrap_err()
        } else {
            store.update(&alpha, first.0, &data).await.unwrap_err()
        };
        assert_eq!(
            ResourceError::from(refused).kind(),
            ResourceErrorKind::Invalid
        );
    }
    let query = TableQuery::new()
        .with_per_page(1)
        .with_sort(TableSort::descending("score"));
    let page = store.list(&alpha, &query).await.unwrap();
    assert_eq!(page.total(), Some(2));
    assert_eq!(page.records()[0].key(), second.to_string());
    assert!(page.records()[0].value().get("secret").is_none());
    assert!(page.records()[0].value().get("tenantId").is_none());
    let mut next_query = query.clone();
    next_query.set_page(2);
    assert_eq!(
        store.list(&alpha, &next_query).await.unwrap().records()[0].key(),
        first.to_string()
    );
    let nullable = store
        .list(
            &alpha,
            &TableQuery::new().with_filter("optionalTag", json!([null])),
        )
        .await
        .unwrap();
    assert_eq!(nullable.total(), Some(2));
    let literal = store
        .list(&alpha, &TableQuery::new().with_search("%_"))
        .await
        .unwrap();
    assert_eq!(literal.total(), Some(1));
    assert_eq!(literal.records()[0].key(), first.to_string());
    let filtered = store
        .list(
            &alpha,
            &TableQuery::new().with_filter("score", json!([11, 99])),
        )
        .await
        .unwrap();
    assert_eq!(filtered.total(), Some(1));
    let mistyped = TableQuery::new().with_filter("score", json!(["eleven"]));
    let refused = ResourceError::from(store.list(&alpha, &mistyped).await.unwrap_err());
    assert_eq!(refused.kind(), ResourceErrorKind::Invalid);
    let grouped = store
        .list(
            &alpha,
            &TableQuery::new().with_group(TableGroup::ascending("displayName")),
        )
        .await
        .unwrap();
    assert_eq!(grouped.groups().len(), 2);
    for query in [
        TableQuery::new().with_sort(TableSort::ascending("secret")),
        TableQuery::new().with_filter("tenantId", json!("beta")),
        TableQuery::new().with_column_search("secret", "server"),
    ] {
        assert!(store.list(&alpha, &query).await.is_err());
    }
    store.delete(&alpha, first.0).await.unwrap();
    assert!(store.find(&alpha, first.0).await.ok().flatten().is_none());
    assert_eq!(
        store
            .find(&beta, foreign.0)
            .await
            .unwrap()
            .unwrap()
            .display_name,
        "Private beta"
    );
    let previous = store.find(&alpha, second.0).await.unwrap().unwrap();
    note::Entity::update_many()
        .col_expr(
            note::Column::TenantId,
            sea_orm::sea_query::Expr::val("beta"),
        )
        .filter(note::Column::Id.eq(previous.id))
        .exec(db)
        .await
        .unwrap();
    assert!(
        store
            .update(&alpha, second.0, &json!({"displayName":"stale owner"}))
            .await
            .is_err()
    );
    assert!(store.delete(&alpha, second.0).await.is_err());
    assert_eq!(
        store
            .find(&beta, second.0)
            .await
            .unwrap()
            .unwrap()
            .display_name,
        "Second"
    );
}

pub(super) async fn composite_keys(db: &DatabaseConnection) {
    let store = SeaOrmStore::<entry::Entity>::new(
        db.clone(),
        [
            ColumnRule::new(entry::Column::Sequence)
                .writable()
                .create_only(),
            ColumnRule::new(entry::Column::Title).writable(),
        ],
        |viewer| async move {
            Ok(DataScope::tenant(
                entry::Column::TenantId,
                viewer.tenant().unwrap(),
            ))
        },
        |record| json!({"title":record.title}),
    )
    .unwrap();
    let key = store
        .create(
            &viewer("alpha/one"),
            &json!({"sequence":7, "title":"Composite"}),
        )
        .await
        .unwrap();
    assert_eq!(key.0, ("alpha/one".to_string(), 7));
    let duplicate = store
        .create(
            &viewer("alpha/one"),
            &json!({"sequence":7, "title":"Duplicate"}),
        )
        .await
        .unwrap_err();
    assert!(duplicate.source().is_some());
    assert_eq!(duplicate.to_string(), "Database operation failed");
    assert_eq!(
        ResourceError::from(duplicate).kind(),
        ResourceErrorKind::Conflict
    );
    let page = store
        .list(&viewer("alpha/one"), &TableQuery::new())
        .await
        .unwrap();
    assert_eq!(
        page.records()[0]
            .key()
            .parse::<RecordKey<(String, i32)>>()
            .unwrap(),
        key
    );
    store
        .update(
            &viewer("alpha/one"),
            key.0.clone(),
            &json!({"sequence":8, "title":"Updated"}),
        )
        .await
        .unwrap();
    assert_eq!(
        store
            .find(&viewer("alpha/one"), key.0.clone())
            .await
            .unwrap()
            .unwrap()
            .title,
        "Updated"
    );
    assert!(
        store
            .find(&viewer("beta"), key.0.clone())
            .await
            .ok()
            .flatten()
            .is_none()
    );
    store.delete(&viewer("alpha/one"), key.0).await.unwrap();
}

pub(super) async fn scope_revocation(db: &DatabaseConnection) {
    let allowed = Arc::new(AtomicBool::new(true));
    let store = notes(db.clone(), allowed.clone());
    let alpha = viewer("revocation");
    let key = store
        .create(&alpha, &json!({"displayName":"Existing", "score":1}))
        .await
        .unwrap();
    let source = store.records(&alpha);
    assert_eq!(
        source.load(&TableQuery::new()).await.unwrap().total(),
        Some(1)
    );
    allowed.store(false, Ordering::SeqCst);
    assert!(source.load(&TableQuery::new()).await.is_err());
    assert!(
        store
            .create(&alpha, &json!({"displayName":"Denied", "score":1}))
            .await
            .is_err()
    );
    assert!(store.find(&alpha, key.0).await.ok().flatten().is_none());
    assert!(
        store
            .update(&alpha, key.0, &json!({"displayName":"Denied"}))
            .await
            .is_err()
    );
    assert!(store.delete(&alpha, key.0).await.is_err());
    allowed.store(true, Ordering::SeqCst);
    assert_eq!(
        store
            .find(&alpha, key.0)
            .await
            .unwrap()
            .unwrap()
            .display_name,
        "Existing"
    );
}

pub(super) async fn write_scope_rollback(db: &DatabaseConnection) {
    let store = SeaOrmStore::<note::Entity>::new(
        db.clone(),
        [
            ColumnRule::new(note::Column::DisplayName).writable(),
            ColumnRule::new(note::Column::Score).writable(),
        ],
        |_| async {
            Ok(DataScope::tenant(note::Column::TenantId, "restricted")
                .restrict(Condition::all().add(note::Column::Score.gt(10))))
        },
        |record| json!({"displayName":record.display_name}),
    )
    .unwrap();
    assert!(
        store
            .create(
                &viewer("restricted"),
                &json!({"displayName":"Outside", "score":0})
            )
            .await
            .is_err()
    );
    assert!(
        note::Entity::find()
            .filter(note::Column::TenantId.eq("restricted"))
            .one(db)
            .await
            .unwrap()
            .is_none()
    );
    let restricted = viewer("restricted");
    let key = store
        .create(&restricted, &json!({"displayName":"Inside", "score":20}))
        .await
        .unwrap();
    let moved = store
        .update(
            &restricted,
            key.0,
            &json!({"displayName":"Moved", "score":0}),
        )
        .await
        .unwrap_err();
    assert_eq!(ResourceError::from(moved).kind(), ResourceErrorKind::Denied);
    let stored = note::Entity::find_by_id(key.0)
        .one(db)
        .await
        .unwrap()
        .unwrap();
    assert_eq!((stored.display_name.as_str(), stored.score), ("Inside", 20));
    store
        .update(&restricted, key.0, &json!({"score":30}))
        .await
        .unwrap();
    assert_eq!(
        store.find(&restricted, key.0).await.unwrap().unwrap().score,
        30
    );
    store.delete(&restricted, key.0).await.unwrap();

    // 服务端分页助手：list_page、paginate_select 与 paginate_query 均下推 COUNT(*)+LIMIT/OFFSET。
    let p1 = store
        .create(&restricted, &json!({"displayName":"PageOne", "score":21}))
        .await
        .unwrap();
    let p2 = store
        .create(&restricted, &json!({"displayName":"PageTwo", "score":22}))
        .await
        .unwrap();
    let listed = store.list_page(&restricted, 1, 1).await.unwrap();
    assert_eq!(listed.records().len(), 1);
    assert_eq!(listed.total(), Some(2));
    let beyond = store.list_page(&restricted, 99, 10).await.unwrap();
    assert!(beyond.records().is_empty());
    assert_eq!(beyond.total(), Some(2));

    let (models, total) = crate::fly::seaorm::paginate_select(
        db,
        note::Entity::find().filter(note::Column::TenantId.eq("restricted")),
        1,
        1,
    )
    .await
    .unwrap();
    assert_eq!(models.len(), 1);
    assert_eq!(total, 2);

    let custom_page = SeaOrmStore::paginate_query(
        db,
        note::Entity::find().filter(note::Column::TenantId.eq("restricted")),
        &TableQuery::new().with_per_page(1).with_page(2),
        |model| {
            Ok(crate::sdui::Record::new(
                model.id.to_string(),
                json!({"score": model.score}),
            ))
        },
    )
    .await
    .unwrap();
    assert_eq!(custom_page.records().len(), 1);
    assert_eq!(custom_page.total(), Some(2));
    store.delete(&restricted, p1.0).await.unwrap();
    store.delete(&restricted, p2.0).await.unwrap();

    // ResourceError::from_db 统一映射且不向前端泄露 SQL 细节。
    let not_found = ResourceError::from_db(sea_orm::DbErr::RecordNotFound("secret sql".into()));
    assert_eq!(not_found.kind(), ResourceErrorKind::NotFound);
    assert!(!not_found.message().contains("secret sql"));

    let failed = ResourceError::from_db(sea_orm::DbErr::ConnectionAcquire(
        sea_orm::ConnAcquireErr::Timeout,
    ));
    assert_eq!(failed.kind(), ResourceErrorKind::Failed);
}
