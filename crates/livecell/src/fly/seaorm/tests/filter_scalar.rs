#![cfg(feature = "fly-sqlite")]

use super::*;
use crate::fly::ResourceErrorKind;
use crate::sdui::{FilterCondition, FilterOp, TableQuery};
use sea_orm::{entity::prelude::*, DatabaseBackend, QueryTrait, Schema};
use serde::{Deserialize, Serialize};

mod item {
    use super::*;

    #[derive(Clone, Debug, PartialEq, DeriveEntityModel, Serialize, Deserialize)]
    #[sea_orm(table_name = "kxed_fly_test_filter_scalars")]
    #[serde(rename_all = "camelCase")]
    pub struct Model {
        #[sea_orm(primary_key)]
        pub id: i64,
        pub tenant_id: String,
        pub name: String,
        pub is_enabled: bool,
        pub optional_flag: Option<bool>,
        pub count: i32,
        pub ratio: f64,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}
}

async fn setup_store() -> (DatabaseConnection, SeaOrmStore<item::Entity>, Viewer) {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    let schema = Schema::new(db.get_database_backend());
    db.execute(&schema.create_table_from_entity(item::Entity))
        .await
        .unwrap();

    let store = SeaOrmStore::<item::Entity>::new(
        db.clone(),
        [
            ColumnRule::new(item::Column::Name)
                .writable()
                .searchable_prefix()
                .filterable_contains(),
            ColumnRule::new(item::Column::IsEnabled)
                .writable()
                .searchable_exact()
                .filterable()
                .filter_ops([FilterOp::Ne, FilterOp::NotIn]),
            ColumnRule::new(item::Column::OptionalFlag)
                .writable()
                .filterable()
                .filter_ops([FilterOp::Ne, FilterOp::NotIn]),
            ColumnRule::new(item::Column::Count)
                .writable()
                .searchable_exact()
                .filterable()
                .filter_ops([FilterOp::Ne, FilterOp::NotIn]),
            ColumnRule::new(item::Column::Ratio)
                .writable()
                .filterable()
                .filter_ops([FilterOp::Ne]),
        ],
        |v| async move {
            Ok(DataScope::tenant(
                item::Column::TenantId,
                v.tenant().unwrap(),
            ))
        },
        |r| {
            json!({
                "name": r.name,
                "isEnabled": r.is_enabled,
                "optionalFlag": r.optional_flag,
                "count": r.count,
                "ratio": r.ratio,
            })
        },
    )
    .unwrap();

    let v = viewer("alpha");
    for (name, is_enabled, optional_flag, count, ratio) in [
        ("true", true, Some(true), 10, 1.5),
        ("42", false, Some(false), -5, 2.25),
        ("ab_1", true, None, 20, 3.5),
        ("abX1", false, Some(true), 30, 4.0),
        ("100%", true, None, 40, 5.0),
        ("1000", false, Some(false), 50, 6.0),
        ("a\\b", true, Some(true), 60, 7.5),
    ] {
        store
            .create(
                &v,
                &json!({
                    "name": name,
                    "isEnabled": is_enabled,
                    "optionalFlag": optional_flag,
                    "count": count,
                    "ratio": ratio,
                }),
            )
            .await
            .unwrap();
    }
    (db, store, v)
}

async fn names_of(
    store: &SeaOrmStore<item::Entity>,
    v: &Viewer,
    query: &TableQuery,
) -> Vec<String> {
    store
        .list(v, query)
        .await
        .unwrap()
        .records()
        .iter()
        .map(|row| row.value()["name"].as_str().unwrap().to_owned())
        .collect()
}

#[tokio::test]
async fn scalar_string_fallback_handles_bool_number_and_preserves_strings() {
    let (_db, store, v) = setup_store().await;

    let count_cases = [
        (
            "bool_str_true",
            TableQuery::new().with_filter("isEnabled", json!("true")),
            4,
        ),
        (
            "bool_str_false",
            TableQuery::new().with_filter("isEnabled", json!("false")),
            3,
        ),
        (
            "bool_str_trimmed_ci",
            TableQuery::new().with_filter("isEnabled", json!(" True ")),
            4,
        ),
        (
            "bool_str_upper_false",
            TableQuery::new().with_filter("isEnabled", json!("FALSE")),
            3,
        ),
        (
            "bool_native_true",
            TableQuery::new().with_filter("isEnabled", json!(true)),
            4,
        ),
        (
            "bool_native_false",
            TableQuery::new().with_filter("isEnabled", json!(false)),
            3,
        ),
        (
            "opt_bool_true",
            TableQuery::new().with_filter("optionalFlag", json!("true")),
            3,
        ),
        (
            "opt_bool_false",
            TableQuery::new().with_filter("optionalFlag", json!("false")),
            2,
        ),
        (
            "opt_bool_null",
            TableQuery::new().with_filter("optionalFlag", json!([null])),
            2,
        ),
        (
            "opt_bool_true_or_null",
            TableQuery::new().with_filter("optionalFlag", json!(["true", null])),
            5,
        ),
        (
            "bool_flat_in",
            TableQuery::new().with_filter("isEnabled", json!(["true", "false"])),
            7,
        ),
        (
            "bool_flat_ne",
            TableQuery::new().with_filter("isEnabled_ne", json!("true")),
            3,
        ),
        (
            "bool_global_search",
            TableQuery::new().with_search("true"),
            4,
        ),
        (
            "bool_col_search",
            TableQuery::new().with_column_search("isEnabled", "false"),
            3,
        ),
        (
            "bool_cond_eq",
            TableQuery::new().with_condition(FilterCondition::eq("isEnabled", json!("false"))),
            3,
        ),
        (
            "bool_cond_ne",
            TableQuery::new().with_condition(FilterCondition::ne("isEnabled", json!("false"))),
            4,
        ),
        (
            "bool_cond_in",
            TableQuery::new()
                .with_condition(FilterCondition::in_values("isEnabled", [json!("false")])),
            3,
        ),
        (
            "bool_cond_not_in",
            TableQuery::new().with_condition(FilterCondition::not_in_values(
                "isEnabled",
                [json!("false")],
            )),
            4,
        ),
        (
            "int_str_eq",
            TableQuery::new().with_filter("count", json!("10")),
            1,
        ),
        (
            "int_str_neg",
            TableQuery::new().with_filter("count", json!("-5")),
            1,
        ),
        (
            "float_str_eq",
            TableQuery::new().with_filter("ratio", json!("1.5")),
            1,
        ),
        (
            "int_str_in",
            TableQuery::new().with_filter("count", json!(["10", "-5"])),
            2,
        ),
        (
            "int_str_ne",
            TableQuery::new().with_filter("count_ne", json!("10")),
            6,
        ),
        (
            "int_str_min_max",
            TableQuery::new()
                .with_filter("count_min", json!("10"))
                .with_filter("count_max", json!("30")),
            3,
        ),
        (
            "float_str_min_max",
            TableQuery::new()
                .with_filter("ratio_min", json!("1.5"))
                .with_filter("ratio_max", json!("3.5")),
            3,
        ),
        ("int_global_search", TableQuery::new().with_search("20"), 1),
        (
            "int_col_search",
            TableQuery::new().with_column_search("count", "10"),
            1,
        ),
        (
            "int_cond_eq",
            TableQuery::new().with_condition(FilterCondition::eq("count", json!("20"))),
            1,
        ),
        (
            "int_cond_ne",
            TableQuery::new().with_condition(FilterCondition::ne("count", json!("20"))),
            6,
        ),
        (
            "int_cond_in",
            TableQuery::new().with_condition(FilterCondition::in_values(
                "count",
                [json!("10"), json!("20")],
            )),
            2,
        ),
        (
            "int_cond_not_in",
            TableQuery::new().with_condition(FilterCondition::not_in_values(
                "count",
                [json!("10"), json!("20")],
            )),
            5,
        ),
        (
            "int_cond_gt_lte",
            TableQuery::new()
                .with_condition(FilterCondition::gt("count", json!("20")))
                .with_condition(FilterCondition::lte("count", json!("50"))),
            3,
        ),
        (
            "int_cond_gte_lt",
            TableQuery::new()
                .with_condition(FilterCondition::gte("count", json!("20")))
                .with_condition(FilterCondition::lt("count", json!("40"))),
            2,
        ),
        (
            "int_cond_between",
            TableQuery::new().with_condition(FilterCondition::between(
                "count",
                json!("10"),
                json!("30"),
            )),
            3,
        ),
    ];
    for (label, query, expected) in count_cases {
        let total = store.list(&v, &query).await.unwrap().total().unwrap();
        assert_eq!(total, expected, "case {label}");
    }

    // 字符串列保留原始文本，不被回退转成布尔或数字
    assert_eq!(
        names_of(
            &store,
            &v,
            &TableQuery::new().with_filter("name", json!("true"))
        )
        .await,
        vec!["true"]
    );
    assert_eq!(
        names_of(
            &store,
            &v,
            &TableQuery::new().with_filter("name", json!("42"))
        )
        .await,
        vec!["42"]
    );

    // 非法标量与非法范围值统一返回 Invalid
    for bad in [
        TableQuery::new().with_filter("isEnabled", json!("not_a_bool")),
        TableQuery::new().with_filter("isEnabled", json!("123")),
        TableQuery::new().with_filter("count", json!("eleven")),
        TableQuery::new().with_filter("count", json!("true")),
        TableQuery::new().with_filter("count", json!("1.5")),
        TableQuery::new().with_condition(FilterCondition::gt("count", json!(null))),
        TableQuery::new().with_filter("count_min", json!([1])),
        TableQuery::new().with_filter("count_min", json!({})),
    ] {
        let err = ResourceError::from(store.list(&v, &bad).await.unwrap_err());
        assert_eq!(err.kind(), ResourceErrorKind::Invalid, "expected Invalid");
    }
}

#[tokio::test]
async fn like_filters_emit_escape_clause_and_match_wildcards_literally() {
    let (_db, store, v) = setup_store().await;

    let queries = [
        TableQuery::new().with_filter("name_prefix", json!("ab_")),
        TableQuery::new().with_filter("name_contains", json!("100%")),
        TableQuery::new().with_condition(FilterCondition::prefix("name", json!("ab_"))),
        TableQuery::new().with_condition(FilterCondition::contains("name", json!("100%"))),
    ];
    for query in &queries {
        let select = store.query(query).unwrap();
        for backend in [
            DatabaseBackend::Sqlite,
            DatabaseBackend::MySql,
            DatabaseBackend::Postgres,
        ] {
            let built = backend.build(select.as_query());
            assert!(
                built.sql.to_ascii_uppercase().contains("ESCAPE"),
                "backend {backend:?} missing ESCAPE: {}",
                built.sql
            );
        }
    }

    assert_eq!(names_of(&store, &v, &queries[0]).await, vec!["ab_1"]);
    assert_eq!(names_of(&store, &v, &queries[1]).await, vec!["100%"]);
    assert_eq!(names_of(&store, &v, &queries[2]).await, vec!["ab_1"]);
    assert_eq!(names_of(&store, &v, &queries[3]).await, vec!["100%"]);
    assert_eq!(
        names_of(
            &store,
            &v,
            &TableQuery::new().with_filter("name_contains", json!("a\\b")),
        )
        .await,
        vec!["a\\b"]
    );
}
