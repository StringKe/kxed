use super::*;
use sea_orm::PaginatorTrait;

pub(in super::super) async fn scope_and_concurrency(db: &DatabaseConnection) {
    let allowed = admitted();
    let relation = relation(db, allowed.clone());
    let viewer = viewer("many-revocation");
    let owner = owner(db, &viewer, "Owner").await;
    let tag = tags(db)
        .create(&viewer, &json!({"name":"Existing"}))
        .await
        .unwrap();
    let pivot = json!({"rank":1});
    let (first, second) = tokio::join!(
        relation.attach(&viewer, owner, tag.0, &pivot),
        relation.attach(&viewer, owner, tag.0, &pivot),
    );
    assert_eq!(first.unwrap(), second.unwrap());
    assert_eq!(
        note_tag::Entity::find()
            .filter(note_tag::Column::NoteId.eq(owner))
            .count(db)
            .await
            .unwrap(),
        1
    );
    let source = relation.records(&viewer, owner);
    for admitted in allowed {
        admitted.store(false, Ordering::SeqCst);
        assert!(source.load(&TableQuery::new()).await.is_err());
        assert!(
            relation
                .find(&viewer, owner, tag.0)
                .await
                .ok()
                .flatten()
                .is_none()
        );
        assert!(
            relation
                .attach(&viewer, owner, tag.0, &pivot)
                .await
                .is_err()
        );
        assert!(
            relation
                .create(&viewer, owner, &json!({"name":"Denied"}), &pivot)
                .await
                .is_err()
        );
        assert!(
            relation
                .update(&viewer, owner, tag.0, &json!({"name":"Denied"}), &pivot)
                .await
                .is_err()
        );
        assert!(
            relation
                .update_pivot(&viewer, owner, tag.0, &pivot)
                .await
                .is_err()
        );
        assert!(relation.detach(&viewer, owner, tag.0).await.is_err());
        assert!(relation.delete(&viewer, owner, tag.0).await.is_err());
        admitted.store(true, Ordering::SeqCst);
    }
    tag::Entity::update_many()
        .col_expr(
            tag::Column::TenantId,
            sea_orm::sea_query::Expr::val("many-transferred"),
        )
        .filter(tag::Column::Id.eq(tag.0))
        .exec(db)
        .await
        .unwrap();
    assert_eq!(
        source.load(&TableQuery::new()).await.unwrap().total(),
        Some(0)
    );
    assert!(
        relation
            .find(&viewer, owner, tag.0)
            .await
            .ok()
            .flatten()
            .is_none()
    );
    assert!(
        relation
            .update_pivot(&viewer, owner, tag.0, &json!({"rank":7}))
            .await
            .is_err()
    );
    assert!(relation.detach(&viewer, owner, tag.0).await.is_err());
    tag::Entity::update_many()
        .col_expr(
            tag::Column::TenantId,
            sea_orm::sea_query::Expr::val(viewer.tenant().unwrap()),
        )
        .filter(tag::Column::Id.eq(tag.0))
        .exec(db)
        .await
        .unwrap();
    note_tag::Entity::update_many()
        .col_expr(note_tag::Column::Rank, sea_orm::sea_query::Expr::val(-1))
        .filter(note_tag::Column::NoteId.eq(owner))
        .exec(db)
        .await
        .unwrap();
    assert_eq!(
        source.load(&TableQuery::new()).await.unwrap().total(),
        Some(0)
    );
    assert!(
        relation
            .attach(&viewer, owner, tag.0, &pivot)
            .await
            .is_err()
    );
    assert!(
        relation
            .find(&viewer, owner, tag.0)
            .await
            .ok()
            .flatten()
            .is_none()
    );
    assert!(relation.detach(&viewer, owner, tag.0).await.is_err());
    assert_eq!(
        note_tag::Entity::find()
            .filter(note_tag::Column::NoteId.eq(owner))
            .count(db)
            .await
            .unwrap(),
        1
    );
    assert_eq!(
        note_tag::Entity::find()
            .filter(note_tag::Column::NoteId.eq(owner))
            .one(db)
            .await
            .unwrap()
            .unwrap()
            .rank,
        -1
    );
}
