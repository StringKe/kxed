use crate::{model, tags};
use kxed_livecell::fly::sdui::{TableQuery, Viewer};
use kxed_livecell::fly::seaorm::{
    sea_orm::{self, entity::prelude::*, ConnectionTrait, DatabaseConnection, Schema},
    ColumnRule, DataScope, SeaOrmStore,
};
use serde::{Deserialize, Serialize};
use serde_json::json;

#[derive(Clone, Debug, PartialEq, DeriveEntityModel, Serialize, Deserialize)]
#[sea_orm(table_name = "note_tags")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub note_id: i64,
    #[sea_orm(primary_key, auto_increment = false)]
    pub tag_id: i64,
    pub tenant: String,
    pub rank: i32,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {
    #[sea_orm(
        belongs_to = "model::Entity",
        from = "Column::NoteId",
        to = "model::Column::Id"
    )]
    Note,
    #[sea_orm(
        belongs_to = "tags::Entity",
        from = "Column::TagId",
        to = "tags::Column::Id"
    )]
    Tag,
}

impl ActiveModelBehavior for ActiveModel {}

pub async fn verify(db: &DatabaseConnection, store: &SeaOrmStore<model::Entity>, owner: i64) {
    let schema = Schema::new(db.get_database_backend());
    db.execute(&schema.create_table_from_entity(tags::Entity))
        .await
        .unwrap();
    db.execute(&schema.create_table_from_entity(Entity))
        .await
        .unwrap();
    let relation = store
        .has_many::<Entity, _, _, _>(
            [(model::Column::Id, Column::NoteId)],
            [ColumnRule::new(Column::Rank).writable().filterable()],
            |viewer| async move { Ok(DataScope::tenant(Column::Tenant, viewer.tenant().unwrap())) },
            |record| json!({"rank":record.rank}),
        )
        .unwrap()
        .many_to_many::<tags::Entity, _, _, _>(
            [(tags::Column::Id, Column::TagId)],
            [ColumnRule::new(tags::Column::Name).writable()],
            |viewer| async move {
                Ok(DataScope::tenant(
                    tags::Column::Tenant,
                    viewer.tenant().unwrap(),
                ))
            },
            |record| json!({"name":record.name}),
        )
        .unwrap();
    let alpha = Viewer::authenticated("member").with_tenant("alpha");
    let beta = Viewer::authenticated("member").with_tenant("beta");
    let tag = relation
        .create(&alpha, owner, &json!({"name":"Tag"}), &json!({"rank":7}))
        .await
        .unwrap();
    let source = relation.records(&alpha, owner);
    let page = source
        .load(&TableQuery::new().with_filter("pivot.rank", json!(7)))
        .await
        .unwrap();
    assert_eq!(page.total(), Some(1));
    assert_eq!(page.records()[0].value()["pivot"]["rank"], 7);
    assert_eq!(
        relation
            .attach(&alpha, owner, tag.0, &json!({"rank":7}))
            .await
            .unwrap()
            .0,
        (owner, tag.0)
    );
    assert!(relation.detach(&beta, owner, tag.0).await.is_err());
    relation
        .update_pivot(&alpha, owner, tag.0, &json!({"rank":8}))
        .await
        .unwrap();
    assert_eq!(
        source
            .load(&TableQuery::new().with_filter("pivot.rank", json!(7)))
            .await
            .unwrap()
            .total(),
        Some(0)
    );
    relation.detach(&alpha, owner, tag.0).await.unwrap();
    assert!(tags::Entity::find_by_id(tag.0)
        .one(db)
        .await
        .unwrap()
        .is_some());
}
