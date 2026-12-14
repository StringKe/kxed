#![cfg(feature = "fly-sqlite")]

use super::*;
use crate::fly::ResourceErrorKind;
use crate::sdui::{FilterCondition, FilterMatch, FilterOp, TableQuery};
use sea_orm::{DatabaseBackend, QueryTrait, Statement};

async fn explain_store(
    db: &DatabaseConnection,
    store: &SeaOrmStore<note::Entity>,
    query: &TableQuery,
) -> String {
    let select = store.query(query).unwrap();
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

#[tokio::test]
async fn strict_indexed_filters_rejects_unsafe_store_declarations() {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    let base = |rules: Vec<ColumnRule<note::Column>>| {
        SeaOrmStore::<note::Entity>::new(
            db.clone(),
            rules,
            |_| async { Ok(DataScope::global()) },
            |r| json!({"displayName": r.display_name}),
        )
        .unwrap()
    };

    assert!(
        base(vec![ColumnRule::new(note::Column::Score).filterable()])
            .with_strict_indexed_filters()
            .is_err()
    );
    assert!(base(vec![ColumnRule::new(note::Column::DisplayName)
        .indexed()
        .filterable_contains()])
    .with_strict_indexed_filters()
    .is_err());
    assert!(base(vec![ColumnRule::new(note::Column::DisplayName)
        .indexed()
        .searchable()])
    .with_strict_indexed_filters()
    .is_err());
    assert!(base(vec![ColumnRule::new(note::Column::Score)
        .indexed()
        .filterable()])
    .with_allow_filter_or(true)
    .with_strict_indexed_filters()
    .is_err());
    assert!(base(vec![
        ColumnRule::new(note::Column::DisplayName)
            .indexed()
            .searchable_prefix()
            .filterable_prefix(),
        ColumnRule::new(note::Column::Score)
            .indexed()
            .filterable_range(),
    ])
    .with_strict_indexed_filters()
    .is_ok());
}

#[tokio::test]
async fn indexed_store_uses_sqlite_indexes_and_evaluates_pushdown() {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    schema(&db).await;
    db.execute_unprepared(
        "CREATE INDEX idx_notes_name_nocase ON kxed_fly_test_notes (display_name COLLATE NOCASE);
         CREATE INDEX idx_notes_score ON kxed_fly_test_notes (score);
         CREATE INDEX idx_notes_tag ON kxed_fly_test_notes (optional_tag);",
    )
    .await
    .unwrap();

    let strict_store = SeaOrmStore::<note::Entity>::new(
        db.clone(),
        [
            ColumnRule::new(note::Column::DisplayName)
                .writable()
                .indexed()
                .searchable_prefix()
                .filterable_prefix(),
            ColumnRule::new(note::Column::Score)
                .writable()
                .indexed()
                .filterable_range()
                .filter_ops([FilterOp::IsNull, FilterOp::IsNotNull, FilterOp::Ne]),
            ColumnRule::new(note::Column::OptionalTag)
                .writable()
                .indexed()
                .filterable_exact(),
        ],
        |viewer| async move {
            Ok(DataScope::tenant(
                note::Column::TenantId,
                viewer.tenant().unwrap(),
            ))
        },
        |r| json!({"displayName": r.display_name, "score": r.score, "optionalTag": r.optional_tag}),
    )
    .unwrap()
    .with_strict_indexed_filters()
    .unwrap();

    let alpha = viewer("alpha");
    for (name, score, tag) in [
        ("ab-alpha", 10, Some("vip")),
        ("ab-beta", 25, None),
        ("zz-gamma", 50, Some("std")),
    ] {
        strict_store
            .create(
                &alpha,
                &json!({"displayName": name, "score": score, "optionalTag": tag}),
            )
            .await
            .unwrap();
    }

    for (label, query) in [
        ("prefix_search", TableQuery::new().with_search("ab-")),
        (
            "prefix_filter",
            TableQuery::new().with_filter("displayName_prefix", json!("ab")),
        ),
        (
            "min_max",
            TableQuery::new()
                .with_filter("score_min", json!(10))
                .with_filter("score_max", json!(30)),
        ),
        (
            "between",
            TableQuery::new().with_condition(FilterCondition::between(
                "score",
                json!(10),
                json!(30),
            )),
        ),
        (
            "exact",
            TableQuery::new().with_condition(FilterCondition::eq("optionalTag", json!("vip"))),
        ),
    ] {
        let plan = explain_store(&db, &strict_store, &query).await;
        assert!(
            plan.contains("USING INDEX") || plan.contains("USING COVERING INDEX"),
            "{label} plan did not use index: {plan}"
        );
        assert!(
            !plan.contains("SCAN kxed_fly_test_notes"),
            "{label} fell back to SCAN: {plan}"
        );
    }

    let prefix_page = strict_store
        .list(&alpha, &TableQuery::new().with_search("ab-"))
        .await
        .unwrap();
    assert_eq!(prefix_page.total(), Some(2));

    let range_page = strict_store
        .list(
            &alpha,
            &TableQuery::new()
                .with_filter("score_min", json!(10))
                .with_filter("score_max", json!(30))
                .with_filter("score_ne", json!(25)),
        )
        .await
        .unwrap();
    assert_eq!(range_page.total(), Some(1));

    let contains_err = strict_store
        .list(
            &alpha,
            &TableQuery::new()
                .with_condition(FilterCondition::contains("displayName", json!("ab"))),
        )
        .await
        .unwrap_err();
    assert_eq!(
        ResourceError::from(contains_err).kind(),
        ResourceErrorKind::Denied
    );

    let or_err = strict_store
        .list(
            &alpha,
            &TableQuery::new()
                .with_filter_match(FilterMatch::Any)
                .with_condition(FilterCondition::eq("score", json!(10))),
        )
        .await
        .unwrap_err();
    assert_eq!(
        ResourceError::from(or_err).kind(),
        ResourceErrorKind::Denied
    );

    let flex_store = SeaOrmStore::<note::Entity>::new(
        db.clone(),
        [
            ColumnRule::new(note::Column::DisplayName)
                .searchable_exact()
                .filterable_contains(),
            ColumnRule::new(note::Column::Score).filterable(),
        ],
        |_| async { Ok(DataScope::tenant(note::Column::TenantId, "alpha")) },
        |r| json!({"displayName": r.display_name, "score": r.score}),
    )
    .unwrap()
    .with_allow_filter_or(true)
    .with_max_filter_conditions(2);

    let or_page = flex_store
        .list(
            &alpha,
            &TableQuery::new()
                .with_filter_match(FilterMatch::Any)
                .with_condition(FilterCondition::contains("displayName", json!("gamma")))
                .with_condition(FilterCondition::lte("score", json!(10))),
        )
        .await
        .unwrap();
    assert_eq!(or_page.total(), Some(2));

    let too_many = flex_store
        .list(
            &alpha,
            &TableQuery::new()
                .with_condition(FilterCondition::eq("score", json!(1)))
                .with_condition(FilterCondition::eq("score", json!(2)))
                .with_condition(FilterCondition::eq("score", json!(3))),
        )
        .await
        .unwrap_err();
    assert_eq!(
        ResourceError::from(too_many).kind(),
        ResourceErrorKind::Invalid
    );

    let alpha_owner = many_to_many::owner(&db, &alpha, "M2M Owner").await;
    let m2m = many_to_many::relation(&db, many_to_many::admitted());
    m2m.create(
        &alpha,
        alpha_owner,
        &json!({"name": "Tag-Alpha"}),
        &json!({"rank": 10, "label": "priority"}),
    )
    .await
    .unwrap();
    m2m.create(
        &alpha,
        alpha_owner,
        &json!({"name": "Tag-Beta"}),
        &json!({"rank": 2, "label": "normal"}),
    )
    .await
    .unwrap();
    let m2m_page = m2m
        .list(
            &alpha,
            alpha_owner,
            &TableQuery::new()
                .with_condition(FilterCondition::gte("pivot.rank", json!(5)))
                .with_condition(FilterCondition::eq("pivot.label", json!("priority"))),
        )
        .await
        .unwrap();
    assert_eq!(m2m_page.total(), Some(1));
    assert_eq!(m2m_page.records()[0].value()["name"], "Tag-Alpha");
}
