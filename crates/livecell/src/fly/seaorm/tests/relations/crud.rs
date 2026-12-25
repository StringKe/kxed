use super::*;

pub(in super::super) async fn crud_and_association(db: &DatabaseConnection) {
    let store = notes(db.clone(), Arc::new(AtomicBool::new(true)));
    let relation = items(&store, Arc::new(AtomicBool::new(true)));
    let alpha = viewer("relation-alpha");
    let beta = viewer("relation-beta");
    let first = owner(&store, alpha.tenant().unwrap(), "First").await;
    let second = owner(&store, alpha.tenant().unwrap(), "Second").await;
    let foreign = owner(&store, beta.tenant().unwrap(), "Foreign").await;
    let id = relation
        .create(
            &alpha,
            first,
            &json!({"title":"Initial", "note_id":foreign, "tenant_id":"relation-beta"}),
        )
        .await
        .unwrap();
    let record = relation.find(&alpha, first, id.0).await.unwrap().unwrap();
    assert_eq!(record.note_id, Some(first));
    assert_eq!(record.tenant_id, alpha.tenant().unwrap());
    assert!(
        relation
            .find(&alpha, second, id.0)
            .await
            .ok()
            .flatten()
            .is_none()
    );
    assert!(
        relation
            .find(&beta, first, id.0)
            .await
            .ok()
            .flatten()
            .is_none()
    );
    relation
        .update(
            &alpha,
            first,
            id.0,
            &json!({"title":"Updated", "note_id":second}),
        )
        .await
        .unwrap();
    assert!(
        relation
            .update(&alpha, second, id.0, &json!({"title":"Stolen"}))
            .await
            .is_err()
    );
    assert!(relation.delete(&alpha, second, id.0).await.is_err());
    let list = relation
        .list(&alpha, first, &TableQuery::new())
        .await
        .unwrap();
    assert_eq!(list.total(), Some(1));
    assert_eq!(
        list.records()[0].value(),
        &json!({"id":id.to_string(), "title":"Updated"})
    );
    assert_eq!(
        relation
            .list(&alpha, second, &TableQuery::new())
            .await
            .unwrap()
            .total(),
        Some(0)
    );
    assert!(
        relation
            .list(&alpha, foreign, &TableQuery::new())
            .await
            .is_err()
    );
    let free = free_item(db, alpha.tenant().unwrap(), "Available").await;
    let foreign_item = free_item(db, beta.tenant().unwrap(), "Private").await;
    assert!(
        relation
            .associate(&alpha, first, foreign_item.id)
            .await
            .is_err()
    );
    assert!(relation.associate(&alpha, foreign, free.id).await.is_err());
    relation.associate(&alpha, first, free.id).await.unwrap();
    relation.associate(&alpha, first, free.id).await.unwrap();
    assert_eq!(
        ResourceError::from(
            relation
                .associate(&alpha, second, free.id)
                .await
                .unwrap_err()
        )
        .kind(),
        ResourceErrorKind::Conflict
    );
    assert!(relation.dissociate(&alpha, second, free.id).await.is_err());
    relation.dissociate(&alpha, first, free.id).await.unwrap();
    assert_eq!(
        item::Entity::find_by_id(free.id)
            .one(db)
            .await
            .unwrap()
            .unwrap()
            .note_id,
        None
    );
    relation.associate(&alpha, second, free.id).await.unwrap();
    assert!(
        relation
            .find(&alpha, first, free.id)
            .await
            .ok()
            .flatten()
            .is_none()
    );
    assert_eq!(
        relation
            .find(&alpha, second, free.id)
            .await
            .unwrap()
            .unwrap()
            .title,
        "Available"
    );
    relation.delete(&alpha, first, id.0).await.unwrap();
    assert!(
        item::Entity::find_by_id(id.0)
            .one(db)
            .await
            .unwrap()
            .is_none()
    );
    assert!(
        store
            .find(&alpha, first)
            .await
            .is_ok_and(|found| found.is_some())
    );
    let required = store
        .has_many::<required_item::Entity, _, _, _>(
            [(note::Column::Id, required_item::Column::NoteId)],
            [ColumnRule::new(required_item::Column::Title).writable()],
            |viewer| async move {
                Ok(DataScope::tenant(
                    required_item::Column::TenantId,
                    viewer.tenant().unwrap(),
                ))
            },
            |record| json!({"title":record.title}),
        )
        .unwrap();
    let required_id = required
        .create(&alpha, first, &json!({"title":"Required"}))
        .await
        .unwrap();
    assert_eq!(
        ResourceError::from(
            required
                .dissociate(&alpha, first, required_id.0)
                .await
                .unwrap_err()
        )
        .kind(),
        ResourceErrorKind::Denied
    );
    assert_eq!(
        required
            .find(&alpha, first, required_id.0)
            .await
            .unwrap()
            .unwrap()
            .note_id,
        first
    );
    let filtered = store
        .has_many::<item::Entity, _, _, _>(
            [(note::Column::Id, item::Column::NoteId)],
            [ColumnRule::new(item::Column::Title).writable()],
            |viewer| async move {
                Ok(
                    DataScope::tenant(item::Column::TenantId, viewer.tenant().unwrap())
                        .restrict(Condition::all().add(item::Column::Title.ne("Forbidden"))),
                )
            },
            |record| json!({"title":record.title}),
        )
        .unwrap();
    assert!(
        filtered
            .create(&alpha, first, &json!({"title":"Forbidden"}))
            .await
            .is_err()
    );
    assert!(
        item::Entity::find()
            .filter(item::Column::Title.eq("Forbidden"))
            .one(db)
            .await
            .unwrap()
            .is_none()
    );
}
