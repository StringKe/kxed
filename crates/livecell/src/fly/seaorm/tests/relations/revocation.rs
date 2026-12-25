use super::*;

pub(in super::super) async fn revoke_and_race(db: &DatabaseConnection) {
    let owner_allowed = Arc::new(AtomicBool::new(true));
    let related_allowed = Arc::new(AtomicBool::new(true));
    let store = notes(db.clone(), owner_allowed.clone());
    let relation = items(&store, related_allowed.clone());
    let alpha = viewer("relation-revoke");
    let first = owner(&store, alpha.tenant().unwrap(), "First").await;
    let second = owner(&store, alpha.tenant().unwrap(), "Second").await;
    let free = free_item(db, alpha.tenant().unwrap(), "Concurrent").await;
    let (left, right) = tokio::join!(
        relation.associate(&alpha, first, free.id),
        relation.associate(&alpha, second, free.id)
    );
    assert_ne!(left.is_ok(), right.is_ok());
    let winning = if left.is_ok() { first } else { second };
    assert_eq!(
        item::Entity::find_by_id(free.id)
            .one(db)
            .await
            .unwrap()
            .unwrap()
            .note_id,
        Some(winning)
    );
    let source = relation.records(&alpha, winning);
    assert_eq!(
        source.load(&TableQuery::new()).await.unwrap().total(),
        Some(1)
    );
    for allowed in [owner_allowed, related_allowed] {
        allowed.store(false, Ordering::SeqCst);
        assert!(source.load(&TableQuery::new()).await.is_err());
        assert!(
            relation
                .find(&alpha, winning, free.id)
                .await
                .ok()
                .flatten()
                .is_none()
        );
        assert!(
            relation
                .create(&alpha, winning, &json!({"title":"Denied"}))
                .await
                .is_err()
        );
        assert!(
            relation
                .update(&alpha, winning, free.id, &json!({"title":"Denied"}))
                .await
                .is_err()
        );
        assert!(relation.delete(&alpha, winning, free.id).await.is_err());
        assert!(relation.associate(&alpha, winning, free.id).await.is_err());
        assert!(relation.dissociate(&alpha, winning, free.id).await.is_err());
        allowed.store(true, Ordering::SeqCst);
    }
    note::Entity::update_many()
        .col_expr(
            note::Column::TenantId,
            sea_orm::sea_query::Expr::val("relation-moved"),
        )
        .filter(note::Column::Id.eq(winning))
        .exec(db)
        .await
        .unwrap();
    assert!(source.load(&TableQuery::new()).await.is_err());
    assert!(
        relation
            .update(&alpha, winning, free.id, &json!({"title":"Stale owner"}))
            .await
            .is_err()
    );
    assert!(relation.dissociate(&alpha, winning, free.id).await.is_err());
    let unchanged = item::Entity::find_by_id(free.id)
        .one(db)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(unchanged.title, "Concurrent");
    assert_eq!(unchanged.note_id, Some(winning));
    let unassigned = free_item(db, alpha.tenant().unwrap(), "Only unassigned").await;
    let restricted = store
        .has_many::<item::Entity, _, _, _>(
            [(note::Column::Id, item::Column::NoteId)],
            [],
            |viewer| async move {
                Ok(
                    DataScope::tenant(item::Column::TenantId, viewer.tenant().unwrap())
                        .restrict(Condition::all().add(item::Column::NoteId.is_null())),
                )
            },
            |record| json!({"title":record.title}),
        )
        .unwrap();
    let unchanged_owner = if winning == first { second } else { first };
    assert!(
        restricted
            .associate(&alpha, unchanged_owner, unassigned.id)
            .await
            .is_err()
    );
    assert_eq!(
        item::Entity::find_by_id(unassigned.id)
            .one(db)
            .await
            .unwrap()
            .unwrap()
            .note_id,
        None
    );
}
