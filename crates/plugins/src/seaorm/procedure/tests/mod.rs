#![cfg(feature = "seaorm-sqlite")]

use crate::seaorm::procedure::{AppCtxList, ListSpec};
use crate::seaorm::{Found, RouteBinding};
use kxed_core::testing::PluginHarness;
use kxed_core::{AppCtx, Collection, PageMeta, StatusCode};
use kxed_runtime::procedure::{FilterValue, ListInput, ProcedureBind, SortDirection, SortKey};
use sea_orm::sea_query::{ColumnDef, Table};
use sea_orm::{ActiveValue::Set, ConnectionTrait, DatabaseConnection, EntityTrait};

pub(super) mod order {
    use sea_orm::entity::prelude::*;

    #[crate::seaorm::audit]
    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "kxed_procedure_orders")]
    pub struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub id: i64,
        pub sku: String,
        pub qty: i32,
        pub status: String,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}
}

const ORDERS: &str = "kxed_procedure_orders";

const SPEC: ListSpec = ListSpec::new()
    .sort(&["qty", "id"])
    .search(&["sku"])
    .filter(&["status"])
    .max_per_page(50);

/// 内存库由 harness 建一次，样本行随后插入；返回的连接与插件发布的同一个池，`ctx.db()` 看到同一份数据。
async fn created() -> (
    kxed_core::testing::RunningPluginHarness,
    std::sync::Arc<DatabaseConnection>,
    AppCtx,
) {
    let running = PluginHarness::new()
        .config_override("database.url", "sqlite::memory:")
        .plugin(crate::seaorm::SeaOrmPlugin::new())
        .boot()
        .await
        .unwrap();
    let db = seed(&running).await;
    let ctx = AppCtx::new(running.app_state());
    (running, db, ctx)
}

mod modes;
mod tenant;

async fn seed(
    running: &kxed_core::testing::RunningPluginHarness,
) -> std::sync::Arc<DatabaseConnection> {
    let db = running.app_state().require::<DatabaseConnection>().unwrap();
    let mut orders = Table::create();
    orders
        .table(ORDERS)
        .col(ColumnDef::new("id").big_integer().not_null().primary_key());
    for name in ["sku", "status"] {
        orders.col(ColumnDef::new(name).string_len(64).not_null());
    }
    orders.col(ColumnDef::new("qty").integer().not_null());
    for column in crate::seaorm::audit::columns(
        crate::seaorm::SqlDialect::Sqlite,
        crate::seaorm::audit::ActorIdKind::BigInt,
    ) {
        orders.col(column);
    }
    db.execute(&orders).await.unwrap();
    for (id, sku, qty, status) in [
        (1_i64, "A-1", 3_i32, "new"),
        (2, "A-2", 1, "new"),
        (3, "B-1", 2, "shipped"),
    ] {
        let row = order::ActiveModel {
            id: Set(id),
            sku: Set(sku.to_owned()),
            qty: Set(qty),
            status: Set(status.to_owned()),
            ..Default::default()
        };
        order::Entity::insert(row).exec(&*db).await.unwrap();
    }
    db
}

fn input(value: serde_json::Value) -> ListInput {
    serde_json::from_value(value).unwrap()
}

fn offset(collection: &Collection<order::Model>) -> (u64, u64) {
    match collection.meta {
        PageMeta::Offset {
            total, per_page, ..
        } => (total, per_page),
        PageMeta::Cursor { .. } => panic!("a ListSpec list pages by offset"),
    }
}

/// 不在 `ListSpec` 清单里的列是 422，不是被悄悄忽略；`trashed`、`parent`、`group`、`after` 缺省都拒绝。
#[tokio::test]
async fn a_list_refuses_columns_and_modes_the_spec_does_not_open() {
    let (mut running, _db, ctx) = created().await;
    for (value, field) in [
        (
            serde_json::json!({ "sort": [{ "column": "status" }] }),
            "sort",
        ),
        (
            serde_json::json!({ "col_search": { "status": "new" } }),
            "col_search",
        ),
        (
            serde_json::json!({ "filters": { "sku": "A-1" } }),
            "filters",
        ),
        (serde_json::json!({ "trashed": true }), "trashed"),
        (serde_json::json!({ "parent": "1" }), "parent"),
        (serde_json::json!({ "group": "status" }), "group"),
        (serde_json::json!({ "after": "cursor" }), "after"),
    ] {
        let error = ctx
            .list::<order::Entity>(&input(value.clone()), &SPEC)
            .await
            .unwrap_err();
        assert_eq!(error.status(), StatusCode::UNPROCESSABLE_ENTITY, "{value}");
        assert_eq!(error.violations()[0].field(), field, "{value}");
    }
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_list_sorts_searches_filters_and_pages_within_the_spec() {
    let (mut running, _db, ctx) = created().await;
    let page = ctx
        .list::<order::Entity>(
            &input(serde_json::json!({
                "sort": [{ "column": "qty", "direction": "desc" }],
                "per_page": 2,
            })),
            &SPEC,
        )
        .await
        .unwrap();
    assert_eq!(offset(&page), (3, 2));
    let qtys: Vec<i32> = page.data.iter().map(|row| row.qty).collect();
    assert_eq!(qtys, [3, 2], "the first page holds the two heaviest rows");

    let searched = ctx
        .list::<order::Entity>(&input(serde_json::json!({ "search": "A-" })), &SPEC)
        .await
        .unwrap();
    assert_eq!(searched.data.len(), 2);

    let filtered = ctx
        .list::<order::Entity>(
            &input(serde_json::json!({ "filters": { "status": "new" } })),
            &SPEC,
        )
        .await
        .unwrap();
    assert_eq!(filtered.data.len(), 2);

    let capped = ctx
        .list::<order::Entity>(&input(serde_json::json!({ "per_page": 10_000 })), &SPEC)
        .await
        .unwrap();
    assert_eq!(offset(&capped).1, 50, "the spec caps the page size");
    running.shutdown().await.unwrap();
}

/// 搜索词里的 `%` 与 `_` 按字面匹配，不是通配符。
#[tokio::test]
async fn a_search_term_is_escaped_before_it_reaches_like() {
    let (mut running, db, ctx) = created().await;
    let row = order::ActiveModel {
        id: Set(4),
        sku: Set("100%".to_owned()),
        qty: Set(9),
        status: Set("new".to_owned()),
        ..Default::default()
    };
    order::Entity::insert(row).exec(&*db).await.unwrap();
    let percent = ctx
        .list::<order::Entity>(&input(serde_json::json!({ "search": "%" })), &SPEC)
        .await
        .unwrap();
    assert_eq!(
        percent.data.len(),
        1,
        "only the literal percent row matches"
    );
    let underscore = ctx
        .list::<order::Entity>(&input(serde_json::json!({ "search": "_" })), &SPEC)
        .await
        .unwrap();
    assert!(underscore.data.is_empty(), "no row holds an underscore");
    running.shutdown().await.unwrap();
}

/// `Found` 的绑定按主键取一行，取不到是 404；`Found` 解引用到模型，`can` 判定的资源类型就是它。
#[tokio::test]
async fn a_bound_record_reads_by_key_or_reports_not_found() {
    let (mut running, _db, ctx) = created().await;
    let found = <Found<order::Entity> as ProcedureBind>::bind(&ctx, 2)
        .await
        .unwrap();
    assert_eq!(found.sku, "A-2");
    assert_eq!(
        <Found<order::Entity> as ProcedureBind>::resource(&found).id,
        2
    );
    let missing = <Found<order::Entity> as ProcedureBind>::bind(&ctx, 99).await;
    assert_eq!(missing.unwrap_err().status(), StatusCode::NOT_FOUND);
    running.shutdown().await.unwrap();
}

#[test]
fn a_sort_key_defaults_to_ascending_and_a_filter_reads_every_untagged_shape() {
    let key: SortKey = serde_json::from_value(serde_json::json!({ "column": "qty" })).unwrap();
    assert_eq!(key.direction, SortDirection::Asc);
    for (value, expected) in [
        (
            serde_json::json!("new"),
            FilterValue::Text("new".to_owned()),
        ),
        (serde_json::json!(3), FilterValue::Number(3.0)),
        (serde_json::json!(true), FilterValue::Bool(true)),
        (
            serde_json::json!(["a", "b"]),
            FilterValue::Many(vec!["a".to_owned(), "b".to_owned()]),
        ),
    ] {
        let parsed: FilterValue = serde_json::from_value(value.clone()).unwrap();
        assert_eq!(parsed, expected, "{value}");
    }
}

#[test]
fn the_list_query_hooks_exist_on_the_route_binding() {
    fn _assert_route_binding<E: RouteBinding>() {}
    _assert_route_binding::<order::Entity>();
}
