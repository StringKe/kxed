use super::*;

pub(in super::super) async fn crud_and_pivot(db: &DatabaseConnection) {
    let alpha = viewer("many-alpha");
    let beta = viewer("many-beta");
    let first = owner(db, &alpha, "First").await;
    let second = owner(db, &alpha, "Second").await;
    let foreign_owner = owner(db, &beta, "Foreign").await;
    let relation = relation(db, admitted());
    let first_tag = relation.create(&alpha, first, &json!({"name":"100%_blue", "tenant_id":"many-beta", "secret":"injected"}), &json!({"rank":1, "note_id":foreign_owner, "tag_id":999, "tenant_id":"many-beta", "secret":"injected"})).await.unwrap();
    let (record, pivot) = relation
        .find(&alpha, first, first_tag.0)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(record.tenant_id, alpha.tenant().unwrap());
    assert_eq!(record.secret, "private");
    assert_eq!((pivot.note_id, pivot.tag_id), (first, first_tag.0));
    assert_eq!(pivot.tenant_id, alpha.tenant().unwrap());
    assert_eq!(pivot.secret, "hidden");
    assert_eq!(
        relation
            .attach(&alpha, first, first_tag.0, &json!({"rank":1}))
            .await
            .unwrap()
            .0,
        pivot.id
    );
    assert_eq!(
        ResourceError::from(
            relation
                .attach(&alpha, first, first_tag.0, &json!({"rank":9}))
                .await
                .unwrap_err()
        )
        .kind(),
        ResourceErrorKind::Conflict
    );
    assert!(
        relation
            .find(&alpha, second, first_tag.0)
            .await
            .ok()
            .flatten()
            .is_none()
    );
    assert!(
        relation
            .find(&beta, first, first_tag.0)
            .await
            .ok()
            .flatten()
            .is_none()
    );
    let foreign_tag = tags(db)
        .create(&beta, &json!({"name":"Foreign"}))
        .await
        .unwrap();
    assert!(
        relation
            .attach(&alpha, first, foreign_tag.0, &json!({"rank":1}))
            .await
            .is_err()
    );
    assert!(
        relation
            .attach(&alpha, foreign_owner, first_tag.0, &json!({"rank":1}))
            .await
            .is_err()
    );
    relation
        .update(
            &alpha,
            first,
            first_tag.0,
            &json!({"name":"Updated", "tenant_id":"many-beta"}),
            &json!({"rank":2, "tag_id":foreign_tag.0, "note_id":second, "tenant_id":"many-beta"}),
        )
        .await
        .unwrap();
    let (record, pivot) = relation
        .find(&alpha, first, first_tag.0)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(record.name, "Updated");
    assert_eq!(
        (pivot.note_id, pivot.tag_id, pivot.rank),
        (first, first_tag.0, 2)
    );
    relation
        .update_pivot(&alpha, first, first_tag.0, &json!({"rank":3}))
        .await
        .unwrap();
    assert!(
        relation
            .update(
                &alpha,
                second,
                first_tag.0,
                &json!({"name":"Stolen"}),
                &json!({"rank":1})
            )
            .await
            .is_err()
    );
    assert!(
        relation
            .update(
                &alpha,
                first,
                first_tag.0,
                &json!({"name":"Rolled back"}),
                &json!({"rank":"invalid"})
            )
            .await
            .is_err()
    );
    assert_eq!(
        relation
            .find(&alpha, first, first_tag.0)
            .await
            .unwrap()
            .unwrap()
            .0
            .name,
        "Updated"
    );
    let second_tag = relation
        .create(
            &alpha,
            first,
            &json!({"name":"100%_literal"}),
            &json!({"rank":4, "label":"source%_only"}),
        )
        .await
        .unwrap();
    let page = relation
        .list(
            &alpha,
            first,
            &TableQuery::new()
                .with_per_page(1)
                .with_sort(TableSort::ascending("name")),
        )
        .await
        .unwrap();
    assert_eq!(page.total(), Some(2));
    assert_eq!(page.records()[0].key(), second_tag.to_string());
    let value = page.records()[0].value();
    assert_eq!(value["name"], "100%_literal");
    assert_eq!(value["pivot"]["rank"], 4);
    assert!(value.get("secret").is_none());
    assert!(value["pivot"].get("secret").is_none());
    let filtered = relation
        .list(&alpha, first, &TableQuery::new().with_search("%_"))
        .await
        .unwrap();
    assert_eq!(filtered.total(), Some(1));
    assert_eq!(filtered.records()[0].key(), second_tag.to_string());
    assert_eq!(
        relation
            .list(
                &alpha,
                first,
                &TableQuery::new().with_filter("name", json!("Updated"))
            )
            .await
            .unwrap()
            .total(),
        Some(1)
    );
    let grouped = relation
        .list(
            &alpha,
            first,
            &TableQuery::new().with_group(TableGroup::ascending("name")),
        )
        .await
        .unwrap();
    assert_eq!(grouped.groups().len(), 2);
    for query in [
        TableQuery::new().with_filter("pivot.rank", json!(4)),
        TableQuery::new().with_column_search("pivot.label", "%_"),
        TableQuery::new().with_search("source%_"),
    ] {
        let page = relation.list(&alpha, first, &query).await.unwrap();
        assert_eq!(page.total(), Some(1));
        assert_eq!(page.records()[0].key(), second_tag.to_string());
    }
    let pivot_order = relation
        .list(
            &alpha,
            first,
            &TableQuery::new().with_sort(TableSort::descending("pivot.rank")),
        )
        .await
        .unwrap();
    assert_eq!(pivot_order.records()[0].key(), second_tag.to_string());
    let pivot_groups = relation
        .list(
            &alpha,
            first,
            &TableQuery::new().with_group(TableGroup::ascending("pivot.rank")),
        )
        .await
        .unwrap();
    assert_eq!(pivot_groups.groups().len(), 2);
    let renamed = relation
        .clone()
        .with_pivot_field("membership")
        .list(
            &alpha,
            first,
            &TableQuery::new().with_filter("membership.rank", json!(4)),
        )
        .await
        .unwrap();
    assert_eq!(renamed.total(), Some(1));
    assert_eq!(renamed.records()[0].value()["membership"]["rank"], 4);
    for query in [
        TableQuery::new().with_filter("pivot.secret", json!("hidden")),
        TableQuery::new().with_sort(TableSort::ascending("pivot.secret")),
        TableQuery::new().with_column_search("pivot.secret", "hidden"),
    ] {
        assert!(relation.list(&alpha, first, &query).await.is_err());
    }
    assert!(
        relation
            .list(
                &alpha,
                first,
                &TableQuery::new().with_filter("secret", json!("private"))
            )
            .await
            .is_err()
    );
    assert!(
        relation
            .create(
                &alpha,
                first,
                &json!({"name":"Invalid pivot"}),
                &json!({"rank":-1})
            )
            .await
            .is_err()
    );
    assert!(
        tag::Entity::find()
            .filter(tag::Column::Name.eq("Invalid pivot"))
            .one(db)
            .await
            .unwrap()
            .is_none()
    );
    relation
        .attach(&alpha, second, first_tag.0, &json!({"rank":5}))
        .await
        .unwrap();
    assert!(relation.delete(&alpha, first, first_tag.0).await.is_err());
    assert!(
        relation
            .find(&alpha, first, first_tag.0)
            .await
            .is_ok_and(|found| found.is_some())
    );
    assert!(
        relation
            .find(&alpha, second, first_tag.0)
            .await
            .is_ok_and(|found| found.is_some())
    );
    relation.detach(&alpha, second, first_tag.0).await.unwrap();
    assert!(
        tags(db)
            .find(&alpha, first_tag.0)
            .await
            .is_ok_and(|found| found.is_some())
    );
    relation.delete(&alpha, first, first_tag.0).await.unwrap();
    assert!(
        tags(db)
            .find(&alpha, first_tag.0)
            .await
            .ok()
            .flatten()
            .is_none()
    );
    relation.detach(&alpha, first, second_tag.0).await.unwrap();
    assert!(
        tags(db)
            .find(&alpha, second_tag.0)
            .await
            .is_ok_and(|found| found.is_some())
    );
    assert_eq!(
        relation
            .records(&alpha, first)
            .load(&TableQuery::new())
            .await
            .unwrap()
            .total(),
        Some(0)
    );
}
