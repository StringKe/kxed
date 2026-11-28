use super::*;
use kxed_livecell_sdui::TableQuery;

async fn line(db: &DatabaseConnection, id: i64) -> ledger_line::Model {
    ledger_line::Entity::find_by_id(id)
        .one(db)
        .await
        .unwrap()
        .unwrap()
}

async fn pivots(db: &DatabaseConnection, owner: i64, target: i64) -> Vec<ledger_label::Model> {
    ledger_label::Entity::find()
        .filter(ledger_label::Column::LedgerId.eq(owner))
        .filter(ledger_label::Column::LabelId.eq(target))
        .all(db)
        .await
        .unwrap()
}

pub(in super::super) async fn has_many_association(db: &DatabaseConnection) {
    let tenant = "audit-lines";
    let owners = ledgers(db).with_audit(recorder()).unwrap();
    let owner = owners
        .create(&actor("1", tenant), &json!({"title":"Owner"}))
        .await
        .unwrap()
        .0;
    let relation = lines(&owners, true);
    let free = seed_line(db, tenant, "Free").await;

    relation
        .associate(&actor("5", tenant), owner, free)
        .await
        .unwrap();
    let attached = line(db, free).await;
    assert_eq!(attached.ledger_id, Some(owner));
    assert_eq!(
        (attached.updated_by_type.as_str(), attached.updated_by_id),
        ("admin", 5)
    );
    assert_eq!(
        (attached.created_by_type.as_str(), attached.created_by_id),
        ("seed", 1)
    );
    relation
        .dissociate(&actor("6", tenant), owner, free)
        .await
        .unwrap();
    let detached = line(db, free).await;
    assert_eq!(detached.ledger_id, None);
    assert_eq!((detached.updated_by_id, detached.created_by_id), (6, 1));
    assert_eq!(detached.created_at, attached.created_at);
    assert!(detached.deleted_at.is_none());

    let child = relation
        .create(&actor("7", tenant), owner, &json!({"title":"Child"}))
        .await
        .unwrap()
        .0;
    let created = line(db, child).await;
    assert_eq!(
        (
            created.ledger_id,
            created.created_by_id,
            created.updated_by_id
        ),
        (Some(owner), 7, 7)
    );
    relation
        .delete(&actor("8", tenant), owner, child)
        .await
        .unwrap();
    let removed = line(db, child).await;
    assert_eq!(
        (
            removed.ledger_id,
            removed.deleted_by_id,
            removed.updated_by_id
        ),
        (Some(owner), Some(8), 8)
    );
    let viewer = actor("8", tenant);
    let page = relation
        .list(&viewer, owner, &TableQuery::new())
        .await
        .unwrap();
    assert_eq!(page.total(), Some(0));
    assert_eq!(
        kind(relation.dissociate(&viewer, owner, child).await),
        ResourceErrorKind::NotFound
    );

    relation.associate(&viewer, owner, free).await.unwrap();
    owners.delete(&actor("9", tenant), owner).await.unwrap();
    assert_eq!(
        kind(relation.list(&viewer, owner, &TableQuery::new()).await),
        ResourceErrorKind::NotFound
    );
    assert_eq!(line(db, free).await.ledger_id, Some(owner));
}

pub(in super::super) async fn many_to_many_restore(db: &DatabaseConnection) {
    let tenant = "audit-labels";
    let owners = ledgers(db).with_audit(recorder()).unwrap();
    let owner = owners
        .create(&actor("1", tenant), &json!({"title":"Tagged"}))
        .await
        .unwrap()
        .0;
    let relation = labels(&owners);
    let target = relation
        .create(
            &actor("2", tenant),
            owner,
            &json!({"name":"Urgent"}),
            &json!({"rank":1}),
        )
        .await
        .unwrap()
        .0;
    let (_, pivot) = relation
        .find(&actor("2", tenant), owner, target)
        .await
        .unwrap()
        .unwrap();
    assert_eq!((pivot.created_by_id, pivot.updated_by_id), (2, 2));

    relation
        .detach(&actor("4", tenant), owner, target)
        .await
        .unwrap();
    let detached = pivots(db, owner, target).await;
    assert_eq!(detached.len(), 1);
    assert_eq!(
        (
            detached[0].id,
            detached[0].deleted_by_id,
            detached[0].updated_by_id
        ),
        (pivot.id, Some(4), 4)
    );
    let viewer = actor("5", tenant);
    assert!(matches!(
        relation.find(&viewer, owner, target).await,
        Ok(None)
    ));
    let page = relation
        .list(&viewer, owner, &TableQuery::new())
        .await
        .unwrap();
    assert_eq!(page.total(), Some(0));

    let restored = relation
        .attach(&viewer, owner, target, &json!({"rank":2}))
        .await
        .unwrap();
    assert_eq!(restored.0, pivot.id);
    let rows = pivots(db, owner, target).await;
    assert_eq!(rows.len(), 1);
    let row = &rows[0];
    assert!(
        row.deleted_at.is_none() && row.deleted_by_id.is_none() && row.deleted_by_type.is_none()
    );
    assert_eq!((row.rank, row.created_by_id, row.updated_by_id), (2, 2, 5));
    assert_eq!(row.created_at, pivot.created_at);
    assert_eq!(
        relation
            .find(&viewer, owner, target)
            .await
            .unwrap()
            .unwrap()
            .1
            .rank,
        2
    );

    relation
        .delete(&actor("6", tenant), owner, target)
        .await
        .unwrap();
    assert_eq!(pivots(db, owner, target).await[0].deleted_by_id, Some(6));
    let urgent = label::Entity::find_by_id(target)
        .one(db)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        (urgent.name.as_str(), urgent.deleted_by_id),
        ("Urgent", Some(6))
    );
    let page = relation
        .list(&viewer, owner, &TableQuery::new())
        .await
        .unwrap();
    assert_eq!(page.total(), Some(0));
}
