use super::super::query::scoped;
use super::super::{AppCtxList, FilterColumnSpec, ListSpec};
use crate::seaorm::found::RouteBinding;
use kxed_core::testing::PluginHarness;
use kxed_core::{AppCtx, StatusCode};
use kxed_runtime::procedure::{FilterMatch, FilterOp, FilterRule, FilterValue, ListInput};
use sea_orm::{
    ActiveValue::Set, ConnectionTrait, DatabaseBackend, DatabaseConnection, EntityTrait,
    QueryTrait, Statement,
};

mod item {
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "kxed_list_filter_items")]
    pub struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub id: i64,
        pub sku: String,
        pub status: String,
        pub qty: i32,
        pub note: Option<String>,
        pub created_at: String,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}
}

impl RouteBinding for item::Entity {}

const INDEXED_SPEC: ListSpec = ListSpec::new()
    .sort(&["qty", "id"])
    .search_prefix(&["sku"])
    .filter_specs(&[
        FilterColumnSpec::prefix("sku").indexed(),
        FilterColumnSpec::exact("status").indexed().allow_ne(),
        FilterColumnSpec::range("qty").indexed().allow_null(),
        FilterColumnSpec::date_range("created_at").indexed(),
    ])
    .assert_indexed();

const FLEX_SPEC: ListSpec = ListSpec::new()
    .sort(&["id"])
    .search(&["note"])
    .search_prefix(&["sku"])
    .filter_specs(&[
        FilterColumnSpec::contains("sku").indexed(),
        FilterColumnSpec::exact("status").indexed().allow_ne(),
        FilterColumnSpec::range("qty").allow_null(),
    ])
    .allow_filter_or()
    .with_max_filter_rules(4);

const UNINDEXED_QTY_SPEC: ListSpec = ListSpec::new()
    .filter_specs(&[FilterColumnSpec::range("qty")])
    .strict_index();

async fn setup() -> (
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
    let db = running.app_state().require::<DatabaseConnection>().unwrap();
    db.execute_unprepared(
        "CREATE TABLE kxed_list_filter_items (
            id INTEGER PRIMARY KEY NOT NULL,
            sku TEXT NOT NULL,
            status TEXT NOT NULL,
            qty INTEGER NOT NULL,
            note TEXT,
            created_at TEXT NOT NULL
        );
        CREATE INDEX idx_items_sku_nocase ON kxed_list_filter_items (sku COLLATE NOCASE);
        CREATE INDEX idx_items_sku ON kxed_list_filter_items (sku);
        CREATE INDEX idx_items_status ON kxed_list_filter_items (status);
        CREATE INDEX idx_items_qty ON kxed_list_filter_items (qty);
        CREATE INDEX idx_items_created_at ON kxed_list_filter_items (created_at);",
    )
    .await
    .unwrap();
    for (id, sku, status, qty, note, created_at) in [
        (
            1,
            "ab-100",
            "new",
            10,
            Some("alpha_item"),
            "2026-12-10T08:00:00Z",
        ),
        (
            2,
            "ab-200",
            "paid",
            25,
            Some("beta%item"),
            "2026-12-15T23:59:59Z",
        ),
        (3, "cd-300", "shipped", 50, None, "2026-12-16T00:00:00Z"),
    ] {
        let row = item::ActiveModel {
            id: Set(id),
            sku: Set(sku.to_owned()),
            status: Set(status.to_owned()),
            qty: Set(qty),
            note: Set(note.map(str::to_owned)),
            created_at: Set(created_at.to_owned()),
        };
        item::Entity::insert(row).exec(&*db).await.unwrap();
    }
    let ctx = AppCtx::new(running.app_state());
    (running, db, ctx)
}

async fn explain(
    db: &DatabaseConnection,
    ctx: &AppCtx,
    input: &ListInput,
    spec: &ListSpec,
) -> String {
    let select = scoped::<item::Entity>(ctx, input, spec).unwrap();
    let built = DatabaseBackend::Sqlite.build(select.as_query());
    let rows = db
        .query_all_raw(Statement {
            sql: format!("EXPLAIN QUERY PLAN {}", built.sql),
            ..built
        })
        .await
        .unwrap();
    rows.into_iter()
        .map(|row| row.try_get_by_index::<String>(3).unwrap_or_default())
        .collect::<Vec<_>>()
        .join(" | ")
}

fn input(value: serde_json::Value) -> ListInput {
    serde_json::from_value(value).unwrap()
}

#[tokio::test]
async fn indexed_spec_uses_indexes_for_eq_prefix_range_between_and_rules() {
    let (mut running, db, ctx) = setup().await;
    let cases = [
        ("eq", serde_json::json!({ "filters": { "status": "new" } })),
        (
            "prefix",
            serde_json::json!({ "filters": { "sku_prefix": "ab" } }),
        ),
        ("search_prefix", serde_json::json!({ "search": "ab" })),
        (
            "min_max",
            serde_json::json!({ "filters": { "qty_min": 10, "qty_max": 30 } }),
        ),
        (
            "between",
            serde_json::json!({
                "filter_rules": [{ "field": "qty", "op": "between", "value": 10, "value_to": 30 }]
            }),
        ),
        (
            "rules_eq_gte",
            serde_json::json!({
                "filter_rules": [
                    { "field": "status", "op": "eq", "value": "paid" },
                    { "field": "qty", "op": "gte", "value": 20 }
                ]
            }),
        ),
    ];
    for (label, json) in cases {
        let plan = explain(&db, &ctx, &input(json), &INDEXED_SPEC).await;
        assert!(
            plan.contains("USING INDEX") || plan.contains("USING COVERING INDEX"),
            "{label} plan did not use index: {plan}"
        );
        assert!(
            !plan.contains("SCAN kxed_list_filter_items"),
            "{label} fell back to SCAN: {plan}"
        );
    }
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn strict_index_and_defaults_enforce_422_contracts() {
    let (mut running, _db, ctx) = setup().await;
    for (label, json, spec, expected_field) in [
        (
            "strict_contains_flat",
            serde_json::json!({ "filters": { "sku_contains": "ab" } }),
            &INDEXED_SPEC,
            "filters",
        ),
        (
            "strict_contains_rule",
            serde_json::json!({
                "filter_rules": [{ "field": "sku", "op": "contains", "value": "ab" }]
            }),
            &INDEXED_SPEC,
            "filter_rules",
        ),
        (
            "undeclared_col",
            serde_json::json!({ "filters": { "note": "alpha" } }),
            &INDEXED_SPEC,
            "filters",
        ),
        (
            "default_any_rejected",
            serde_json::json!({
                "filter_match": "any",
                "filter_rules": [{ "field": "status", "op": "eq", "value": "new" }]
            }),
            &INDEXED_SPEC,
            "filter_match",
        ),
        (
            "unindexed_in_strict",
            serde_json::json!({ "filters": { "qty": 10 } }),
            &UNINDEXED_QTY_SPEC,
            "filters",
        ),
        (
            "too_many_rules",
            serde_json::json!({
                "filter_rules": [
                    { "field": "status", "op": "eq", "value": "a" },
                    { "field": "status", "op": "eq", "value": "b" },
                    { "field": "status", "op": "eq", "value": "c" },
                    { "field": "status", "op": "eq", "value": "d" },
                    { "field": "status", "op": "eq", "value": "e" }
                ]
            }),
            &FLEX_SPEC,
            "filter_rules",
        ),
    ] {
        let err = ctx
            .list::<item::Entity>(&input(json), spec)
            .await
            .unwrap_err();
        assert_eq!(err.status(), StatusCode::UNPROCESSABLE_ENTITY, "{label}");
        assert_eq!(err.violations()[0].field(), expected_field, "{label}");
    }
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn flat_suffixes_date_range_and_or_rules_filter_rows_accurately() {
    let (mut running, _db, ctx) = setup().await;
    let prefix = ctx
        .list::<item::Entity>(
            &input(serde_json::json!({ "search": "ab-" })),
            &INDEXED_SPEC,
        )
        .await
        .unwrap();
    assert_eq!(prefix.data.iter().map(|r| r.id).collect::<Vec<_>>(), [1, 2]);

    let date_window = ctx
        .list::<item::Entity>(
            &input(serde_json::json!({
                "filters": { "created_at_from": "2026-12-15", "created_at_to": "2026-12-15" }
            })),
            &INDEXED_SPEC,
        )
        .await
        .unwrap();
    assert_eq!(
        date_window.data.iter().map(|r| r.id).collect::<Vec<_>>(),
        [2]
    );

    let null_rows = ctx
        .list::<item::Entity>(
            &input(serde_json::json!({ "filters": { "qty_null": false, "status_ne": "shipped" } })),
            &INDEXED_SPEC,
        )
        .await
        .unwrap();
    assert_eq!(
        null_rows.data.iter().map(|r| r.id).collect::<Vec<_>>(),
        [1, 2]
    );

    let or_rules = ctx
        .list::<item::Entity>(
            &ListInput {
                filter_match: FilterMatch::Any,
                filter_rules: vec![
                    FilterRule {
                        field: "status".to_owned(),
                        op: FilterOp::Eq,
                        value: Some(FilterValue::Text("new".to_owned())),
                        value_to: None,
                    },
                    FilterRule {
                        field: "qty".to_owned(),
                        op: FilterOp::Gte,
                        value: Some(FilterValue::Number(50.0)),
                        value_to: None,
                    },
                ],
                ..Default::default()
            },
            &FLEX_SPEC,
        )
        .await
        .unwrap();
    assert_eq!(
        or_rules.data.iter().map(|r| r.id).collect::<Vec<_>>(),
        [1, 3]
    );

    let contains = ctx
        .list::<item::Entity>(
            &input(serde_json::json!({ "filters": { "sku_contains": "200" } })),
            &FLEX_SPEC,
        )
        .await
        .unwrap();
    assert_eq!(contains.data.iter().map(|r| r.id).collect::<Vec<_>>(), [2]);
    running.shutdown().await.unwrap();
}
