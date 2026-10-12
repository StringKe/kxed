use kxed::plugins::seaorm::sea_orm::sea_query::{
    ColumnDef, Table, TableCreateStatement, TableDropStatement,
};
use kxed::plugins::seaorm::sea_orm::{EntityTrait, Select};
use kxed::plugins::search::{IndexSchema, Searchable};
use kxed::serde_json::{json, Value};

pub(crate) mod entity {
    use kxed::plugins::seaorm::sea_orm::{self, entity::prelude::*};

    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "articles")]
    pub struct Model {
        #[sea_orm(primary_key)]
        pub id: i64,
        pub title: String,
        pub body: String,
        pub category: String,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}
}

pub(crate) use entity::Entity as Article;

impl Searchable for Article {
    const INDEX: &'static str = "articles";
    type Doc = Value;

    fn key(model: &entity::Model) -> String {
        model.id.to_string()
    }

    fn document(model: &entity::Model) -> Option<Value> {
        Some(json!({
            "id": model.id,
            "title": model.title,
            "body": model.body,
            "category": model.category,
        }))
    }

    fn schema() -> IndexSchema {
        IndexSchema::of::<Article>(Self::INDEX)
            .searchable(["title", "body"])
            .filterable(["category"])
    }

    fn visible() -> Select<Article> {
        Article::find()
    }
}

pub(crate) fn create_table() -> TableCreateStatement {
    Table::create()
        .table("articles")
        .if_not_exists()
        .col(
            ColumnDef::new("id")
                .big_integer()
                .not_null()
                .auto_increment()
                .primary_key(),
        )
        .col(ColumnDef::new("title").string_len(200).not_null())
        .col(ColumnDef::new("body").text().not_null())
        .col(ColumnDef::new("category").string_len(40).not_null())
        .to_owned()
}

pub(crate) fn drop_table() -> TableDropStatement {
    Table::drop().table("articles").to_owned()
}
