use crate::lake::stub::{schema, serve, Stub, FINAL, SEARCH_FIRST, SEARCH_PAGE1};
use kxed_plugins::seaorm::sea_orm::{ConnectionTrait, Database, EntityTrait, Select};
use kxed_plugins::search::{IndexSchema, Scope, Search, SearchRequest, Searchable};
use serde_json::Value;
use std::sync::Arc;

mod order {
    use kxed_plugins::seaorm::sea_orm::{self, entity::prelude::*};

    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "orders")]
    pub struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub id: i64,
        pub tenant_id: i64,
        pub title: String,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}
}

impl Searchable for order::Entity {
    const INDEX: &'static str = "orders";
    type Doc = Value;

    fn key(model: &order::Model) -> String {
        model.id.to_string()
    }

    fn document(_: &order::Model) -> Option<Value> {
        None
    }

    fn schema() -> IndexSchema {
        schema()
    }

    fn visible() -> Select<Self> {
        Self::find()
    }
}

/// 业务行在 TiDB（这里用 SQLite 代替），Lake 只给出有序 key；不在业务库或不在 scope 内的 key 计入 stale。
#[tokio::test]
async fn lake_keys_hydrate_from_the_business_database() {
    let stub = Arc::new(Stub::default());
    stub.post(200, SEARCH_FIRST);
    stub.get("/v1/query/q-search/page/1", SEARCH_PAGE1);
    stub.get("/v1/query/q-search/final", FINAL);
    let db = Arc::new(Database::connect("sqlite::memory:").await.unwrap());
    let ddl = "CREATE TABLE orders (id BIGINT PRIMARY KEY, tenant_id BIGINT NOT NULL, title TEXT NOT NULL)";
    db.execute_unprepared(ddl).await.unwrap();
    let rows = "INSERT INTO orders VALUES (1, 8, 'other tenant'), (3, 7, 'Rust order')";
    db.execute_unprepared(rows).await.unwrap();
    let search = Search::new(serve(&stub).await, db);
    let request = SearchRequest::new(Scope::tenant("tenant_id", 7)).text("rust");
    let page = search.search::<order::Entity>(request).await.unwrap();
    let ids: Vec<i64> = page.models.iter().map(|model| model.id).collect();
    assert_eq!((ids, page.stale), (vec![3], 1));
}
