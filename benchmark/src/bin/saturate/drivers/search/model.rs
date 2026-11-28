use kxed::plugins::seaorm::sea_orm::{ConnectionTrait, DatabaseConnection, EntityTrait, Select};
use kxed::plugins::search::{IndexSchema, Searchable};
use kxed::serde_json::{json, Value};

pub(super) const TABLE: &str = "saturate_search_items";

pub(super) mod item {
    use kxed::plugins::seaorm::sea_orm::{self, entity::prelude::*};

    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "saturate_search_items")]
    pub struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub id: i64,
        pub title: String,
        pub views: i64,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}
}

pub(super) use item::Entity as Item;

impl Searchable for Item {
    const INDEX: &'static str = "saturate_items";
    type Doc = Value;

    fn key(model: &item::Model) -> String {
        model.id.to_string()
    }

    fn document(model: &item::Model) -> Option<Value> {
        Some(json!({"id": model.id, "title": model.title, "views": model.views}))
    }

    fn schema() -> IndexSchema {
        IndexSchema::of::<Item>(Self::INDEX)
            .searchable(["title"])
            .filterable(["id", "views"])
            .sortable(["views"])
    }

    fn visible() -> Select<Item> {
        Item::find()
    }
}

/// 建表并写入 id 为 1..=rows 的行。
pub(super) async fn create_table(db: &DatabaseConnection, rows: u32) -> Result<(), String> {
    run(db, format!("CREATE TABLE {TABLE} (id BIGINT NOT NULL PRIMARY KEY, title TEXT NOT NULL, views BIGINT NOT NULL)")).await?;
    run(db, format!("WITH RECURSIVE s(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM s WHERE n < {rows}) INSERT INTO {TABLE} (id, title, views) SELECT n, 'item ' || n, n % 100 FROM s")).await
}

/// 写入 id 为 base+1..=base+count、title 为 8192 字节的行。
pub(super) async fn add_oversized(
    db: &DatabaseConnection,
    base: i64,
    count: u32,
) -> Result<(), String> {
    run(db, format!("WITH RECURSIVE s(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM s WHERE n < {count}) INSERT INTO {TABLE} (id, title, views) SELECT {base} + n, replace(hex(zeroblob(4096)), '00', 'x'), 0 FROM s")).await
}

async fn run(db: &DatabaseConnection, sql: String) -> Result<(), String> {
    db.execute_unprepared(&sql)
        .await
        .map(|_| ())
        .map_err(|error| format!("setup statement failed: {error}"))
}
