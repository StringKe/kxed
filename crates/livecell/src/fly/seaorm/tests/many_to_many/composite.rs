use super::*;

pub(in super::super) async fn composite_keys(db: &DatabaseConnection) {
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
    let viewer = viewer("many-composite");
    let owner = store
        .create(&viewer, &json!({"sequence":1, "title":"Owner"}))
        .await
        .unwrap();
    let target = store
        .create(&viewer, &json!({"sequence":2, "title":"Target"}))
        .await
        .unwrap();
    let links = store
        .has_many::<entry_link::Entity, _, _, _>(
            [
                (entry::Column::TenantId, entry_link::Column::OwnerTenant),
                (entry::Column::Sequence, entry_link::Column::OwnerSequence),
            ],
            [ColumnRule::new(entry_link::Column::Label).writable()],
            |viewer| async move {
                Ok(
                    DataScope::tenant(entry_link::Column::OwnerTenant, viewer.tenant().unwrap())
                        .bind(entry_link::Column::RelatedTenant, viewer.tenant().unwrap()),
                )
            },
            |record| json!({"label":record.label}),
        )
        .unwrap();
    assert!(
        links
            .clone()
            .many_to_many::<entry::Entity, _, _, _>(
                [(entry::Column::Sequence, entry_link::Column::RelatedSequence)],
                [],
                |_| async { Ok(DataScope::global()) },
                |_| json!({}),
            )
            .is_err()
    );
    let relation = links
        .many_to_many::<entry::Entity, _, _, _>(
            [
                (entry::Column::TenantId, entry_link::Column::RelatedTenant),
                (entry::Column::Sequence, entry_link::Column::RelatedSequence),
            ],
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
    let pivot = relation
        .attach(
            &viewer,
            owner.0.clone(),
            target.0.clone(),
            &json!({"label":"Linked"}),
        )
        .await
        .unwrap();
    assert_eq!(
        pivot.0,
        (
            viewer.tenant().unwrap().to_string(),
            1,
            viewer.tenant().unwrap().to_string(),
            2
        )
    );
    let page = relation
        .list(&viewer, owner.0.clone(), &TableQuery::new())
        .await
        .unwrap();
    assert_eq!(page.records()[0].key(), target.to_string());
    assert_eq!(page.records()[0].value()["pivot"]["id"], pivot.to_string());
    relation
        .update(
            &viewer,
            owner.0.clone(),
            target.0.clone(),
            &json!({"title":"Edited"}),
            &json!({"label":"Changed", "related_sequence":9}),
        )
        .await
        .unwrap();
    let (record, link) = relation
        .find(&viewer, owner.0.clone(), target.0.clone())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(record.title, "Edited");
    assert_eq!((link.related_sequence, link.label.as_str()), (2, "Changed"));
    relation
        .detach(&viewer, owner.0.clone(), target.0.clone())
        .await
        .unwrap();
    assert!(
        store
            .find(&viewer, target.0)
            .await
            .is_ok_and(|found| found.is_some())
    );
    let created = relation
        .create(
            &viewer,
            owner.0.clone(),
            &json!({"sequence":3, "title":"Created"}),
            &json!({"label":"Together"}),
        )
        .await
        .unwrap();
    relation
        .delete(&viewer, owner.0, created.0.clone())
        .await
        .unwrap();
    assert!(
        store
            .find(&viewer, created.0)
            .await
            .ok()
            .flatten()
            .is_none()
    );
}
