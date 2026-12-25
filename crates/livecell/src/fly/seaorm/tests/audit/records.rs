use super::*;
use crate::sdui::{TableQuery, TableSort};

async fn stored(db: &DatabaseConnection, id: i64) -> ledger::Model {
    ledger::Entity::find_by_id(id)
        .one(db)
        .await
        .unwrap()
        .unwrap()
}

pub(in super::super) async fn stamps_and_soft_delete(db: &DatabaseConnection) {
    let tenant = "audit-stamps";
    let store = ledgers(db).with_audit(recorder()).unwrap();
    let id = store
        .create(
            &actor("7", tenant),
            &json!({"title":"Draft", "created_by_id":99, "deleted_at":"2020-01-01T00:00:00Z", "tenant_id":"other"}),
        )
        .await
        .unwrap()
        .0;
    let created = stored(db, id).await;
    assert_eq!(created.tenant_id, tenant);
    assert_eq!(
        (created.created_by_type.as_str(), created.created_by_id),
        ("admin", 7)
    );
    assert_eq!(
        (created.updated_by_type.as_str(), created.updated_by_id),
        ("admin", 7)
    );
    assert_eq!(created.updated_at, created.created_at);
    assert_eq!(created.created_at.nanosecond() % 1_000, 0);
    assert!(
        (DateTimeUtc::now_utc() - created.created_at)
            .whole_seconds()
            .abs()
            < 60
    );
    assert!(created.deleted_at.is_none() && created.deleted_by_id.is_none());

    store
        .update(
            &actor("8", tenant),
            id,
            &json!({"title":"Final", "created_by_id":99}),
        )
        .await
        .unwrap();
    let updated = stored(db, id).await;
    assert_eq!(updated.title, "Final");
    assert_eq!(
        (updated.created_by_id, updated.created_at),
        (7, created.created_at)
    );
    assert_eq!(
        (updated.updated_by_type.as_str(), updated.updated_by_id),
        ("admin", 8)
    );
    assert!(updated.updated_at >= created.updated_at);
    assert!(updated.deleted_at.is_none());

    store.delete(&actor("9", tenant), id).await.unwrap();
    let removed = stored(db, id).await;
    assert_eq!(removed.title, "Final");
    assert_eq!(
        (removed.deleted_by_type.as_deref(), removed.deleted_by_id),
        (Some("admin"), Some(9))
    );
    assert_eq!(removed.deleted_at, Some(removed.updated_at));
    assert_eq!((removed.updated_by_id, removed.created_by_id), (9, 7));
    let late = actor("10", tenant);
    assert_eq!(
        kind(store.delete(&late, id).await),
        ResourceErrorKind::NotFound
    );
    assert_eq!(
        kind(store.update(&late, id, &json!({"title":"Revived"})).await),
        ResourceErrorKind::NotFound
    );
    assert!(matches!(store.find(&late, id).await, Ok(None)));
    let unchanged = stored(db, id).await;
    assert_eq!(
        (unchanged.title.as_str(), unchanged.deleted_by_id),
        ("Final", Some(9))
    );
}

pub(in super::super) async fn visibility_and_scope(db: &DatabaseConnection) {
    let tenant = "audit-visible";
    let member = actor("7", tenant);
    let store = ledgers(db).with_audit(recorder()).unwrap();
    let mut ids = Vec::new();
    for title in ["Kept", "Second", "Removed"] {
        ids.push(
            store
                .create(&member, &json!({"title":title}))
                .await
                .unwrap()
                .0,
        );
    }
    let restricted = seed_ledger(db, tenant, "Restricted").await;
    store
        .create(&actor("7", "audit-foreign"), &json!({"title":"Kept"}))
        .await
        .unwrap();
    store.delete(&member, ids[2]).await.unwrap();

    let page = store
        .list(
            &member,
            &TableQuery::new().with_sort(TableSort::ascending("title")),
        )
        .await
        .unwrap();
    assert_eq!(page.total(), Some(2));
    assert_eq!(titles(&page), ["Kept", "Second"]);
    let loaded = store
        .records(&member)
        .load(&TableQuery::new())
        .await
        .unwrap();
    assert_eq!(titles(&loaded), ["Kept", "Second"]);
    for (title, total) in [("Removed", 0), ("Restricted", 0), ("Kept", 1)] {
        let query = TableQuery::new().with_filter("title", json!(title));
        let filtered = store.list(&member, &query).await.unwrap();
        assert_eq!(filtered.total(), Some(total));
    }
    for id in [ids[2], restricted] {
        assert!(matches!(store.find(&member, id).await, Ok(None)));
        assert_eq!(
            kind(store.update(&member, id, &json!({"title":"Changed"})).await),
            ResourceErrorKind::NotFound
        );
        assert_eq!(
            kind(store.delete(&member, id).await),
            ResourceErrorKind::NotFound
        );
    }
    assert_eq!(stored(db, restricted).await.deleted_at, None);

    let mut query = TableQuery::new().cursor_pagination().with_per_page(1);
    let mut seen = Vec::new();
    loop {
        let page = store.list(&member, &query).await.unwrap();
        seen.extend(titles(&page));
        let Some(next) = page.cursors().unwrap().next().map(str::to_string) else {
            break;
        };
        query.set_cursor(Some(next));
        assert!(seen.len() < 5);
    }
    assert_eq!(seen, ["Kept", "Second"]);
}

pub(in super::super) async fn fail_closed(db: &DatabaseConnection) {
    let tenant = "audit-closed";
    let member = actor("7", tenant);
    let seeded = seed_ledger(db, tenant, "Seeded").await;
    let plain = ledgers(db);
    assert_eq!(
        kind(plain.list(&member, &TableQuery::new()).await),
        ResourceErrorKind::Failed
    );
    assert_eq!(
        kind(plain.find(&member, seeded).await),
        ResourceErrorKind::Failed
    );
    assert_eq!(
        kind(plain.create(&member, &json!({"title":"Unaudited"})).await),
        ResourceErrorKind::Failed
    );
    assert_eq!(
        kind(
            plain
                .update(&member, seeded, &json!({"title":"Unaudited"}))
                .await
        ),
        ResourceErrorKind::Failed
    );
    assert_eq!(
        kind(plain.delete(&member, seeded).await),
        ResourceErrorKind::Failed
    );
    assert!(
        plain
            .records(&member)
            .load(&TableQuery::new())
            .await
            .is_err()
    );

    let audited = ledgers(db).with_audit(recorder()).unwrap();
    let unaudited_lines = lines(&audited, false);
    assert_eq!(
        kind(
            unaudited_lines
                .create(&member, seeded, &json!({"title":"Line"}))
                .await
        ),
        ResourceErrorKind::Failed
    );
    assert_eq!(
        kind(
            unaudited_lines
                .list(&member, seeded, &TableQuery::new())
                .await
        ),
        ResourceErrorKind::Failed
    );
    assert_eq!(
        kind(
            lines(&plain, true)
                .list(&member, seeded, &TableQuery::new())
                .await
        ),
        ResourceErrorKind::Failed
    );

    let rejected = actor("not-a-number", tenant);
    assert_eq!(
        kind(
            audited
                .create(&rejected, &json!({"title":"Rejected"}))
                .await
        ),
        ResourceErrorKind::Denied
    );
    assert_eq!(
        kind(
            audited
                .update(&rejected, seeded, &json!({"title":"Rejected"}))
                .await
        ),
        ResourceErrorKind::Denied
    );
    assert_eq!(
        kind(audited.delete(&rejected, seeded).await),
        ResourceErrorKind::Denied
    );
    assert_eq!(
        audited
            .find(&rejected, seeded)
            .await
            .unwrap()
            .unwrap()
            .title,
        "Seeded"
    );
    let untouched = stored(db, seeded).await;
    assert_eq!(
        (untouched.title.as_str(), untouched.updated_by_id),
        ("Seeded", 1)
    );
    assert!(untouched.deleted_at.is_none());
    for title in ["Unaudited", "Rejected"] {
        assert!(
            ledger::Entity::find()
                .filter(ledger::Column::Title.eq(title))
                .one(db)
                .await
                .unwrap()
                .is_none()
        );
    }
    assert!(
        ledger_line::Entity::find()
            .filter(ledger_line::Column::Title.eq("Line"))
            .one(db)
            .await
            .unwrap()
            .is_none()
    );

    let foreign = notes(db.clone(), Arc::new(AtomicBool::new(true))).with_audit(recorder());
    assert_eq!(
        foreign.err().map(|error| error.kind()),
        Some(ResourceErrorKind::Failed)
    );
    let writable = SeaOrmStore::<ledger::Entity>::new(
        db.clone(),
        [ColumnRule::new(ledger::Column::CreatedById).writable()],
        |viewer| async move {
            Ok(DataScope::tenant(
                ledger::Column::TenantId,
                viewer.tenant().unwrap(),
            ))
        },
        |record: &ledger::Model| json!({"title":record.title}),
    )
    .unwrap();
    assert!(writable.with_audit(recorder()).is_err());
}
