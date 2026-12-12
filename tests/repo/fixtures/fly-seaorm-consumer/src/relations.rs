use crate::model;
use kxed_livecell::fly::sdui::{TableQuery, Viewer};
use kxed_livecell::fly::seaorm::{
    sea_orm::{self, entity::prelude::*, ConnectionTrait, DatabaseConnection, Schema},
    ColumnRule, DataScope, SeaOrmStore,
};
use serde::{Deserialize, Serialize};
use serde_json::json;

#[derive(Clone, Debug, PartialEq, DeriveEntityModel, Serialize, Deserialize)]
#[sea_orm(table_name = "comments")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    pub tenant: String,
    pub note_id: Option<i64>,
    pub text: String,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {
    #[sea_orm(
        belongs_to = "model::Entity",
        from = "Column::NoteId",
        to = "model::Column::Id"
    )]
    Note,
}

impl ActiveModelBehavior for ActiveModel {}

pub async fn verify(db: &DatabaseConnection, store: &SeaOrmStore<model::Entity>, owner: i64) {
    db.execute(&Schema::new(db.get_database_backend()).create_table_from_entity(Entity))
        .await
        .unwrap();
    let relation = store
        .has_many::<Entity, _, _, _>(
            [(model::Column::Id, Column::NoteId)],
            [ColumnRule::new(Column::Text).writable()],
            |viewer| async move { Ok(DataScope::tenant(Column::Tenant, viewer.tenant().unwrap())) },
            |record| json!({"text":record.text}),
        )
        .unwrap();
    let alpha = Viewer::authenticated("member").with_tenant("alpha");
    let beta = Viewer::authenticated("member").with_tenant("beta");
    let comment = relation
        .create(&alpha, owner, &json!({"text":"Related", "note_id":999}))
        .await
        .unwrap();
    let source = relation.records(&alpha, owner);
    assert_eq!(
        source.load(&TableQuery::new()).await.unwrap().total(),
        Some(1)
    );
    assert!(relation
        .find(&beta, owner, comment.0)
        .await
        .ok()
        .flatten()
        .is_none());
    relation.dissociate(&alpha, owner, comment.0).await.unwrap();
    assert_eq!(
        source.load(&TableQuery::new()).await.unwrap().total(),
        Some(0)
    );
    relation.associate(&alpha, owner, comment.0).await.unwrap();
    assert_eq!(
        relation
            .find(&alpha, owner, comment.0)
            .await
            .unwrap()
            .unwrap()
            .note_id,
        Some(owner)
    );
    crate::relation_pages::verify(relation, store.clone(), owner, comment.0).await;
}
