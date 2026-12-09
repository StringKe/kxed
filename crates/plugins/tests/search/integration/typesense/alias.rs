use super::{engine, random_index, schema, seed, tenant};
use kxed_plugins::analytics::{AnalyticsEngine, AnalyticsQuery, Comparison, Dimension, Metric};
use kxed_plugins::search::{
    IndexWriter, Scope, SearchEngine, SearchError, SearchRequest, SortOrder, Total,
};
use serde_json::json;

#[tokio::test]
#[ignore = "requires KXED_TEST_SEARCH_TYPESENSE_URL pointing to a disposable Typesense instance"]
async fn swap_alias_points_collections() {
    let engine = engine();
    let alias = random_index();
    let first = random_index();
    let second = random_index();
    engine.ensure_index(&schema(&first)).await.unwrap();
    engine.ensure_index(&schema(&second)).await.unwrap();
    engine
        .upsert(
            &second,
            "9",
            1,
            json!({"tenant_id": 1, "title": "fresh", "body": "b", "status": "draft", "views": 1}),
        )
        .await
        .unwrap();

    let previous = engine.swap_alias(&alias, &first).await.unwrap();
    assert_eq!(previous, None);
    let previous = engine.swap_alias(&alias, &second).await.unwrap();
    assert_eq!(previous.as_deref(), Some(first.as_str()));
    // 切换已生效但回包丢失时的重试：当前对外服务的集合返回 `None`，避免被误删。
    assert_eq!(engine.swap_alias(&alias, &second).await.unwrap(), None);
    assert_eq!(
        engine.alias_target(&alias).await.unwrap(),
        Some(second.clone())
    );

    let request = SearchRequest::new(Scope::global()).text("fresh");
    let hits = engine.search(&schema(&alias), &request).await.unwrap();
    assert_eq!(hits.keys, vec!["9".to_owned()]);

    engine.delete_index(&first).await.unwrap();
    engine.delete_index(&second).await.unwrap();
}

/// 首次重建前同名位置是具体 collection；切换为别名后该具体集合被移除，别名仅暴露目标集合数据。
#[tokio::test]
#[ignore = "requires KXED_TEST_SEARCH_TYPESENSE_URL pointing to a disposable Typesense instance"]
async fn alias_replaces_a_concrete_collection() {
    let engine = engine();
    let alias = random_index();
    let physical = random_index();
    engine.ensure_index(&schema(&alias)).await.unwrap();
    engine.ensure_index(&schema(&physical)).await.unwrap();
    let doc = |title: &str| json!({"tenant_id": 1, "title": title, "body": "b", "status": "draft", "views": 1});
    engine.upsert(&alias, "1", 1, doc("stale")).await.unwrap();
    engine
        .upsert(&physical, "2", 1, doc("fresh"))
        .await
        .unwrap();

    let previous = engine.swap_alias(&alias, &physical).await.unwrap();
    assert_eq!(previous.as_deref(), Some(alias.as_str()));
    let all = SearchRequest::new(Scope::global());
    let hits = engine.search(&schema(&alias), &all).await.unwrap();
    assert_eq!(hits.keys, vec!["2".to_owned()]);
    engine.upsert(&alias, "3", 2, doc("later")).await.unwrap();
    let hits = engine
        .search(
            &schema(&physical),
            &all.clone().sort("views", SortOrder::Asc),
        )
        .await
        .unwrap();
    assert_eq!(hits.total, Total::Exact(2));
    engine.flush(&alias).await.unwrap();

    engine.delete_index(&physical).await.unwrap();
}

#[tokio::test]
#[ignore = "requires KXED_TEST_SEARCH_TYPESENSE_URL pointing to a disposable Typesense instance"]
async fn analytics_grouped_count_stats_and_unsupported() {
    let fixture = seed().await;
    let grouped = AnalyticsQuery::new(schema(&fixture.index), tenant(1))
        .group_by(Dimension::field("status"))
        .metric(Metric::Count);
    let rows = fixture.engine.analyze(&grouped).await.unwrap();
    assert_eq!(
        rows.rows,
        vec![
            vec![json!("draft"), json!(2)],
            vec![json!("published"), json!(2)]
        ]
    );

    let stats = AnalyticsQuery::new(schema(&fixture.index), tenant(1))
        .metric(Metric::Count)
        .metric(Metric::Sum("views".to_owned()))
        .metric(Metric::Avg("views".to_owned()))
        .metric(Metric::Min("views".to_owned()))
        .metric(Metric::Max("views".to_owned()));
    let rows = fixture.engine.analyze(&stats).await.unwrap();
    assert_eq!(
        rows.rows,
        vec![vec![
            json!(4),
            json!(110.0),
            json!(27.5),
            json!(10.0),
            json!(50.0)
        ]]
    );

    for unsupported in [
        AnalyticsQuery::new(schema(&fixture.index), tenant(1))
            .metric(Metric::CountDistinct("status".to_owned())),
        AnalyticsQuery::new(schema(&fixture.index), tenant(1))
            .group_by(Dimension::field("status"))
            .metric(Metric::Count)
            .having(Metric::Count, Comparison::Gte, 1.0),
        AnalyticsQuery::new(schema(&fixture.index), tenant(1))
            .group_by(Dimension::field("status"))
            .metric(Metric::Sum("views".to_owned())),
    ] {
        let error = fixture.engine.analyze(&unsupported).await.unwrap_err();
        assert!(matches!(error, SearchError::Unsupported(_)), "{error}");
    }
    fixture.cleanup().await;
}
