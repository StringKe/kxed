mod filters;

use super::query::scoped;
use super::{AppCtxList, ListSpec};
use kxed_core::testing::PluginHarness;
use kxed_core::{AppCtx, PageMeta};
use kxed_runtime::procedure::ListInput;
use sea_orm::sea_query::{ColumnDef, Table};
use sea_orm::{
    ActiveValue::Set, ConnectionTrait, DatabaseBackend, DatabaseConnection, EntityTrait, QueryTrait,
};

mod item {
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "kxed_list_sort_items")]
    pub struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub id: i64,
        pub group_key: String,
        pub score: i32,
        pub created_at: i64,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}

    impl crate::seaorm::RouteBinding for Entity {}
}

const ITEM_SPEC: ListSpec = ListSpec::new()
    .sort(&["created_at", "score", "id"])
    .group(&["group_key"]);

const DEFAULT_AND_CURSOR_DESC_SPEC: ListSpec = ListSpec::new()
    .sort(&["created_at", "score", "id"])
    .default_sort_desc("created_at")
    .after_desc(&["created_at", "id"]);

fn list_input(value: serde_json::Value) -> ListInput {
    serde_json::from_value(value).unwrap()
}

async fn setup_db() -> (kxed_core::testing::RunningPluginHarness, AppCtx) {
    let running = PluginHarness::new()
        .config_override("database.url", "sqlite::memory:")
        .plugin(crate::seaorm::SeaOrmPlugin::new())
        .boot()
        .await
        .unwrap();
    let db = running.app_state().require::<DatabaseConnection>().unwrap();
    let mut table = Table::create();
    table
        .table("kxed_list_sort_items")
        .col(ColumnDef::new("id").big_integer().not_null().primary_key())
        .col(ColumnDef::new("group_key").string_len(32).not_null())
        .col(ColumnDef::new("score").integer().not_null())
        .col(ColumnDef::new("created_at").big_integer().not_null());
    db.execute(&table).await.unwrap();
    for (id, group_key, score, created_at) in [
        (1_i64, "a", 10_i32, 100_i64),
        (2, "a", 10, 100),
        (3, "a", 20, 100),
        (4, "b", 10, 200),
    ] {
        item::Entity::insert(item::ActiveModel {
            id: Set(id),
            group_key: Set(group_key.to_owned()),
            score: Set(score),
            created_at: Set(created_at),
        })
        .exec(&*db)
        .await
        .unwrap();
    }
    let ctx = AppCtx::new(running.app_state());
    (running, ctx)
}

#[tokio::test]
async fn scoped_deduplicates_sort_columns_and_aligns_pk_tiebreaker_direction() {
    let (mut running, ctx) = setup_db().await;

    // 倒序排序时，去重重复列并追加同向主键 tie-breaker（id DESC），确保无混合方向 filesort。
    let desc_input = list_input(serde_json::json!({
        "sort": [
            { "column": "created_at", "direction": "desc" },
            { "column": "score", "direction": "desc" },
            { "column": "created_at", "direction": "asc" }
        ]
    }));
    let sql = scoped::<item::Entity>(&ctx, &desc_input, &ITEM_SPEC)
        .unwrap()
        .build(DatabaseBackend::Sqlite)
        .to_string();
    assert!(
        sql.ends_with(
            "ORDER BY \"kxed_list_sort_items\".\"created_at\" DESC, \"kxed_list_sort_items\".\"score\" DESC, \"kxed_list_sort_items\".\"id\" DESC"
        ),
        "{sql}"
    );
    let page = ctx
        .list::<item::Entity>(&desc_input, &ITEM_SPEC)
        .await
        .unwrap();
    let ids: Vec<i64> = page.data.iter().map(|r| r.id).collect();
    assert_eq!(ids, [4, 3, 2, 1]);

    // 用户显式按主键排序时，不再重复追加主键列。
    let pk_input = list_input(serde_json::json!({
        "sort": [{ "column": "id", "direction": "desc" }]
    }));
    let pk_sql = scoped::<item::Entity>(&ctx, &pk_input, &ITEM_SPEC)
        .unwrap()
        .build(DatabaseBackend::Sqlite)
        .to_string();
    assert!(
        pk_sql.ends_with("ORDER BY \"kxed_list_sort_items\".\"id\" DESC"),
        "{pk_sql}"
    );
    assert_eq!(pk_sql.matches("\"id\"").count(), 2, "{pk_sql}");

    // 无排序时默认按主键升序，保证分页稳定。
    let plain_sql = scoped::<item::Entity>(&ctx, &ListInput::default(), &ITEM_SPEC)
        .unwrap()
        .build(DatabaseBackend::Sqlite)
        .to_string();
    assert!(
        plain_sql.ends_with("ORDER BY \"kxed_list_sort_items\".\"id\" ASC"),
        "{plain_sql}"
    );

    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn default_sort_desc_and_after_desc_order_by_created_at_and_pk_desc() {
    let (mut running, ctx) = setup_db().await;

    // 未传 input.sort 时生效 default_sort_desc("created_at") 并跟随追加 id DESC tie-breaker。
    let default_sql =
        scoped::<item::Entity>(&ctx, &ListInput::default(), &DEFAULT_AND_CURSOR_DESC_SPEC)
            .unwrap()
            .build(DatabaseBackend::Sqlite)
            .to_string();
    assert!(
        default_sql.ends_with(
            "ORDER BY \"kxed_list_sort_items\".\"created_at\" DESC, \"kxed_list_sort_items\".\"id\" DESC"
        ),
        "{default_sql}"
    );
    let default_page = ctx
        .list::<item::Entity>(&ListInput::default(), &DEFAULT_AND_CURSOR_DESC_SPEC)
        .await
        .unwrap();
    let default_ids: Vec<i64> = default_page.data.iter().map(|r| r.id).collect();
    assert_eq!(default_ids, [4, 3, 2, 1]);

    // 显式传 input.sort 时覆盖 default_sort_desc，且 tie-breaker 改跟用户排序方向。
    let override_input = list_input(serde_json::json!({
        "sort": [{ "column": "score", "direction": "asc" }]
    }));
    let override_sql = scoped::<item::Entity>(&ctx, &override_input, &DEFAULT_AND_CURSOR_DESC_SPEC)
        .unwrap()
        .build(DatabaseBackend::Sqlite)
        .to_string();
    assert!(
        override_sql.ends_with(
            "ORDER BY \"kxed_list_sort_items\".\"score\" ASC, \"kxed_list_sort_items\".\"id\" ASC"
        ),
        "{override_sql}"
    );

    // after_desc 倒序游标分页完整遍历且与 default_sort_desc 互不冲突。
    let mut seen = Vec::new();
    let mut after = String::new();
    loop {
        let page = ctx
            .list::<item::Entity>(
                &list_input(serde_json::json!({ "after": after, "per_page": 2 })),
                &DEFAULT_AND_CURSOR_DESC_SPEC,
            )
            .await
            .unwrap();
        seen.extend(page.data.iter().map(|r| r.id));
        let PageMeta::Cursor { next_cursor, .. } = page.meta else {
            panic!("expected cursor pagination");
        };
        match next_cursor {
            Some(token) => after = token,
            None => break,
        }
    }
    assert_eq!(seen, [4, 3, 2, 1]);

    running.shutdown().await.unwrap();
}
