#![cfg(feature = "fly-sqlite")]

use super::*;
use crate::fly::ResourceErrorKind;
use crate::fly::seaorm::filter_helpers::{
    FunnelOutcome, exists_subquery, in_values_chunked, require_at_most_one_group,
};
use crate::sdui::TableQuery;
use sea_orm::{
    Condition, DatabaseBackend, ExprTrait, QueryTrait, Statement, sea_query::Query as SeaQuery,
};
use std::sync::atomic::{AtomicUsize, Ordering};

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
    assert!(
        base(vec![
            ColumnRule::new(note::Column::DisplayName)
                .indexed()
                .filterable_contains()
        ])
        .with_strict_indexed_filters()
        .is_err()
    );
    assert!(
        base(vec![
            ColumnRule::new(note::Column::DisplayName)
                .indexed()
                .searchable()
        ])
        .with_strict_indexed_filters()
        .is_err()
    );
    assert!(
        base(vec![
            ColumnRule::new(note::Column::DisplayName)
                .indexed()
                .searchable_prefix()
                .filterable_prefix(),
            ColumnRule::new(note::Column::Score)
                .indexed()
                .filterable_range(),
        ])
        .with_strict_indexed_filters()
        .is_ok()
    );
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
                .filterable_range(),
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
            "exact",
            TableQuery::new().with_filter("optionalTag", json!("vip")),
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
                .with_filter("score_max", json!(30)),
        )
        .await
        .unwrap();
    assert_eq!(range_page.total(), Some(2));

    let contains_err = strict_store
        .list(
            &alpha,
            &TableQuery::new().with_filter("displayName_contains", json!("ab")),
        )
        .await
        .unwrap_err();
    assert_eq!(
        ResourceError::from(contains_err).kind(),
        ResourceErrorKind::Denied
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
                .with_filter("pivot.rank_min", json!(5))
                .with_filter("pivot.label", json!("priority")),
        )
        .await
        .unwrap();
    assert_eq!(m2m_page.total(), Some(1));
    assert_eq!(m2m_page.records()[0].value()["name"], "Tag-Alpha");
}

#[tokio::test]
async fn query_funnel_supports_cross_table_subquery_chunked_in_short_circuit_and_scope() {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    schema(&db).await;
    // 模拟「用户(notes) -> 订单(note_orders) -> 商品(products)」多表漏斗：
    // 在 notes 列表的 UI 上按商品 SKU 筛用户，底层跨表 EXISTS 与异步漏斗短路，且租户 DataScope 始终外层 AND 兜底。
    db.execute_unprepared(
        "CREATE TABLE note_orders (id INTEGER PRIMARY KEY, note_id INTEGER NOT NULL, sku TEXT NOT NULL);
         INSERT INTO note_orders (id, note_id, sku) VALUES (1, 1, 'SKU-GOLD'), (2, 2, 'SKU-SILVER'), (3, 3, 'SKU-GOLD');",
    )
    .await
    .unwrap();

    let stage2_calls = Arc::new(AtomicUsize::new(0));
    let stage2_probe = stage2_calls.clone();

    let store = SeaOrmStore::<note::Entity>::new(
        db.clone(),
        [
            ColumnRule::new(note::Column::DisplayName)
                .writable()
                .filterable_exact(),
            ColumnRule::new(note::Column::Score)
                .writable()
                .filterable_range(),
        ],
        |viewer| async move {
            Ok(DataScope::tenant(
                note::Column::TenantId,
                viewer.tenant().unwrap(),
            ))
        },
        |r| json!({"displayName": r.display_name, "score": r.score}),
    )
    .unwrap()
    .with_query_filter(["batch_names", "bought_sku"], |_viewer, query| {
        require_at_most_one_group(
            query,
            &[
                ("批量名称", &["batch_names"]),
                ("已购商品", &["bought_sku"]),
            ],
        )?;
        let mut cond = Condition::all();
        let names = query
            .filter_batch("batch_names", 10_000)
            .map_err(ResourceError::from)?;
        if let Some(in_cond) = in_values_chunked(note::Column::DisplayName, names, 2) {
            cond = cond.add(in_cond);
        }
        if let Some(sku) = query.filter_str("bought_sku") {
            let sub = SeaQuery::select()
                .expr(sea_orm::sea_query::Expr::val(1))
                .from(sea_orm::sea_query::Alias::new("note_orders"))
                .and_where(
                    sea_orm::sea_query::Expr::col((
                        sea_orm::sea_query::Alias::new("note_orders"),
                        sea_orm::sea_query::Alias::new("note_id"),
                    ))
                    .equals((note::Entity, note::Column::Id)),
                )
                .and_where(
                    sea_orm::sea_query::Expr::col((
                        sea_orm::sea_query::Alias::new("note_orders"),
                        sea_orm::sea_query::Alias::new("sku"),
                    ))
                    .eq(sku),
                )
                .to_owned();
            cond = cond.add(exists_subquery(sub));
        }
        Ok(Some(cond))
    })
    .with_async_query_filter(["async_tag"], |db, _viewer, query| async move {
        let Some(tag) = query.filter_str("async_tag") else {
            return Ok(FunnelOutcome::Pass);
        };
        let rows = db
            .query_all_raw(Statement::from_sql_and_values(
                DatabaseBackend::Sqlite,
                "SELECT note_id FROM note_orders WHERE sku = ?",
                vec![tag.into()],
            ))
            .await?;
        let ids: Vec<i64> = rows
            .into_iter()
            .filter_map(|r| r.try_get_by_index::<i64>(0).ok())
            .collect();
        Ok(FunnelOutcome::from_in_values(note::Column::Id, ids, 500))
    })
    .with_async_query_filter(
        ["async_tag", "second_stage"],
        move |_db, _viewer, _query| {
            let probe = stage2_probe.clone();
            async move {
                probe.fetch_add(1, Ordering::SeqCst);
                Ok(FunnelOutcome::Pass)
            }
        },
    );

    let alpha = viewer("alpha");
    let beta = viewer("beta");
    store
        .create(&alpha, &json!({"displayName": "u1", "score": 10}))
        .await
        .unwrap();
    store
        .create(&alpha, &json!({"displayName": "u2", "score": 20}))
        .await
        .unwrap();
    store
        .create(&beta, &json!({"displayName": "u3", "score": 30}))
        .await
        .unwrap();

    // 跨表 EXISTS 漏斗：note 1 (alpha) 与 note 3 (beta) 都买了 SKU-GOLD，但外层 tenant DataScope 只放行 alpha 的 note 1。
    let by_sku = store
        .list(
            &alpha,
            &TableQuery::new().with_filter("bought_sku", json!("SKU-GOLD")),
        )
        .await
        .unwrap();
    assert_eq!(by_sku.total(), Some(1));
    assert_eq!(by_sku.records()[0].value()["displayName"], "u1");

    // 分片 IN（chunk_size = 2，3 个元素拆成 2 个 IN 经 OR 组合），仍不突破外层 tenant DataScope。
    let by_batch = store
        .list(
            &alpha,
            &TableQuery::new().with_filter("batch_names", json!("u1,u2,u3")),
        )
        .await
        .unwrap();
    assert_eq!(by_batch.total(), Some(2));

    // 互斥分组校验拦截同时填两组。
    let conflict = store
        .list(
            &alpha,
            &TableQuery::new()
                .with_filter("batch_names", json!("u1"))
                .with_filter("bought_sku", json!("SKU-GOLD")),
        )
        .await
        .unwrap_err();
    assert_eq!(
        ResourceError::from(conflict).kind(),
        ResourceErrorKind::Invalid
    );

    // 异步漏斗无命中时立即短路返回空页，后续阶段不执行。
    let empty = store
        .list(
            &alpha,
            &TableQuery::new().with_filter("async_tag", json!("SKU-NONE")),
        )
        .await
        .unwrap();
    assert_eq!(empty.total(), Some(0));
    assert!(empty.records().is_empty());
    assert_eq!(stage2_calls.load(Ordering::SeqCst), 0);
}
