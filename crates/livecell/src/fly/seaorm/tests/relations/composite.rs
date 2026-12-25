use super::*;

pub(in super::super) async fn composite_owner(db: &DatabaseConnection) {
    let store = SeaOrmStore::<entry::Entity>::new(
        db.clone(),
        [
            ColumnRule::new(entry::Column::Sequence).create_only(),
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
    let viewer = viewer("relation-composite");
    let key = store
        .create(&viewer, &json!({"sequence":5, "title":"Owner"}))
        .await
        .unwrap();
    let relation = store
        .has_many::<part::Entity, _, _, _>(
            [
                (entry::Column::TenantId, part::Column::TenantId),
                (entry::Column::Sequence, part::Column::OwnerSequence),
            ],
            [ColumnRule::new(part::Column::Title).writable()],
            |viewer| async move {
                Ok(DataScope::tenant(
                    part::Column::TenantId,
                    viewer.tenant().unwrap(),
                ))
            },
            |record| json!({"title":record.title}),
        )
        .unwrap();
    let child = relation
        .create(&viewer, key.0.clone(), &json!({"title":"Child"}))
        .await
        .unwrap();
    relation
        .dissociate(&viewer, key.0.clone(), child.0)
        .await
        .unwrap();
    let detached = part::Entity::find_by_id(child.0)
        .one(db)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(detached.tenant_id, viewer.tenant().unwrap());
    assert_eq!(detached.owner_sequence, None);
    relation
        .associate(&viewer, key.0.clone(), child.0)
        .await
        .unwrap();
    assert_eq!(
        relation
            .find(&viewer, key.0.clone(), child.0)
            .await
            .unwrap()
            .unwrap()
            .owner_sequence,
        Some(5)
    );
    for keys in [
        vec![(entry::Column::Sequence, part::Column::OwnerSequence)],
        vec![
            (entry::Column::TenantId, part::Column::TenantId),
            (entry::Column::Sequence, part::Column::TenantId),
        ],
        vec![
            (entry::Column::TenantId, part::Column::OwnerSequence),
            (entry::Column::Sequence, part::Column::TenantId),
        ],
    ] {
        assert!(
            store
                .has_many::<part::Entity, _, _, _>(
                    keys,
                    [],
                    |_| async { Ok(DataScope::global()) },
                    |_: &part::Model| json!({})
                )
                .is_err()
        );
    }
    let immutable = store
        .has_many::<entry::Entity, _, _, _>(
            [
                (entry::Column::TenantId, entry::Column::TenantId),
                (entry::Column::Sequence, entry::Column::Sequence),
            ],
            [],
            |viewer| async move {
                Ok(DataScope::tenant(
                    entry::Column::TenantId,
                    viewer.tenant().unwrap(),
                ))
            },
            |record: &entry::Model| json!({"title":record.title}),
        )
        .unwrap();
    assert_eq!(
        ResourceError::from(
            immutable
                .dissociate(&viewer, key.0.clone(), key.0.clone())
                .await
                .unwrap_err()
        )
        .kind(),
        ResourceErrorKind::Denied
    );
    assert!(
        store
            .find(&viewer, key.0.clone())
            .await
            .is_ok_and(|found| found.is_some())
    );
    relation.delete(&viewer, key.0, child.0).await.unwrap();
}
