use kxed_plugin_search::{
    AnalyticsEngine, AnalyticsQuery, Comparison, Dimension, FieldType, Filter, IndexOperation,
    IndexSchema, IndexWriter, Metric, OperationOutcome, Scope, SearchEngine, SearchError,
    SearchRequest, SortOrder, Total, TypesenseEngine,
};
use serde_json::json;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

fn url() -> String {
    std::env::var("KXED_TEST_SEARCH_TYPESENSE_URL").expect("set KXED_TEST_SEARCH_TYPESENSE_URL")
}

fn api_key() -> String {
    std::env::var("KXED_TEST_SEARCH_TYPESENSE_KEY").unwrap_or_default()
}

fn engine() -> TypesenseEngine {
    TypesenseEngine::new(&url(), &api_key(), Duration::from_secs(10)).unwrap()
}

fn random_index() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let next = NEXT.fetch_add(1, Ordering::Relaxed);
    format!(
        "kxed_search_typesense_{}_{nanos}_{next}",
        std::process::id()
    )
}

fn schema(index: &str) -> IndexSchema {
    IndexSchema::new(index, index, "id")
        .searchable(["title", "body"])
        .filterable(["tenant_id", "status", "views", "title"])
        .sortable(["views"])
        .aggregatable(["status", "views"])
        .types([
            ("tenant_id", FieldType::Int),
            ("status", FieldType::Text),
            ("views", FieldType::Int),
        ])
}

fn tenant(id: i64) -> Scope {
    Scope::tenant("tenant_id", id)
}

/// 建 collection、灌入固定数据集；`Drop` 不能是 async，测试结束前显式调用 `cleanup`。
struct Fixture {
    engine: TypesenseEngine,
    index: String,
}

async fn seed() -> Fixture {
    let engine = engine();
    let index = random_index();
    engine.ensure_index(&schema(&index)).await.unwrap();
    let ops = vec![
        IndexOperation::Upsert {
            key: "1".to_owned(),
            version: 1,
            document: json!({"tenant_id": 1, "title": "Rust search engine", "body": "fast", "status": "published", "views": 10}),
        },
        IndexOperation::Upsert {
            key: "2".to_owned(),
            version: 1,
            document: json!({"tenant_id": 1, "title": "Rust analytics", "body": "buckets", "status": "draft", "views": 20}),
        },
        IndexOperation::Upsert {
            key: "3".to_owned(),
            version: 1,
            document: json!({"tenant_id": 1, "title": "Rust, (fast) engine", "body": "offset limit", "status": "published", "views": 30}),
        },
        IndexOperation::Upsert {
            key: "4".to_owned(),
            version: 1,
            document: json!({"tenant_id": 2, "title": "Rust tenants", "body": "isolation", "status": "published", "views": 40}),
        },
        IndexOperation::Upsert {
            key: "5".to_owned(),
            version: 1,
            document: json!({"tenant_id": 1, "title": "backtick test", "body": "other", "status": "draft", "views": 50}),
        },
    ];
    let outcomes = engine.upsert_batch(&index, ops).await.unwrap();
    assert_eq!(outcomes, vec![OperationOutcome::Applied; 5]);
    Fixture { engine, index }
}

impl Fixture {
    async fn cleanup(self) {
        self.engine.delete_index(&self.index).await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires KXED_TEST_SEARCH_TYPESENSE_URL pointing to a disposable Typesense instance"]
async fn text_and_scope_and_sort() {
    let fixture = seed().await;
    let schema = schema(&fixture.index);
    let request = SearchRequest::new(tenant(1))
        .text("rust")
        .sort("views", SortOrder::Asc);
    let hits = fixture.engine.search(&schema, &request).await.unwrap();
    assert_eq!(
        hits.keys,
        vec!["1".to_owned(), "2".to_owned(), "3".to_owned()]
    );
    assert_eq!(hits.total, Total::Exact(3));

    let other_tenant = SearchRequest::new(tenant(2)).text("rust");
    let hits = fixture.engine.search(&schema, &other_tenant).await.unwrap();
    assert_eq!(hits.keys, vec!["4".to_owned()]);
    fixture.cleanup().await;
}

#[tokio::test]
#[ignore = "requires KXED_TEST_SEARCH_TYPESENSE_URL pointing to a disposable Typesense instance"]
async fn filters_and_escaping() {
    let fixture = seed().await;
    let schema = schema(&fixture.index);
    let published = SearchRequest::new(tenant(1))
        .filter(Filter::eq("status", "published"))
        .sort("views", SortOrder::Asc);
    let hits = fixture.engine.search(&schema, &published).await.unwrap();
    assert_eq!(hits.keys, vec!["1".to_owned(), "3".to_owned()]);

    let range = SearchRequest::new(tenant(1))
        .filter(Filter::range(
            "views",
            std::ops::Bound::Included(kxed_plugin_search::FilterValue::Int(15)),
            std::ops::Bound::Excluded(kxed_plugin_search::FilterValue::Int(30)),
        ))
        .sort("views", SortOrder::Asc);
    let hits = fixture.engine.search(&schema, &range).await.unwrap();
    assert_eq!(hits.keys, vec!["2".to_owned()]);

    // 值里带逗号、括号和空格，命中 filter.rs 的反引号转义路径。
    let quoted = SearchRequest::new(tenant(1)).filter(Filter::eq("title", "Rust, (fast) engine"));
    let hits = fixture.engine.search(&schema, &quoted).await.unwrap();
    assert_eq!(hits.keys, vec!["3".to_owned()]);

    // 反引号没有官方转义方式，值里带反引号的过滤请求直接拒绝，不拼出语义错误的表达式。
    let backtick = SearchRequest::new(tenant(1)).filter(Filter::eq("title", "a`b"));
    let error = fixture.engine.search(&schema, &backtick).await.unwrap_err();
    assert!(matches!(error, SearchError::InvalidRequest(_)), "{error}");
    fixture.cleanup().await;
}

#[tokio::test]
#[ignore = "requires KXED_TEST_SEARCH_TYPESENSE_URL pointing to a disposable Typesense instance"]
async fn delete_and_missing_index() {
    let fixture = seed().await;
    let outcome = fixture.engine.delete(&fixture.index, "1", 2).await.unwrap();
    assert_eq!(outcome, OperationOutcome::Applied);
    // 删除一个原本就不存在的 id 不算失败。
    let again = fixture.engine.delete(&fixture.index, "1", 3).await.unwrap();
    assert_eq!(again, OperationOutcome::Applied);

    let schema = schema(&fixture.index);
    let hits = fixture
        .engine
        .search(
            &schema,
            &SearchRequest::new(tenant(1))
                .text("rust")
                .sort("views", SortOrder::Asc),
        )
        .await
        .unwrap();
    assert_eq!(hits.keys, vec!["2".to_owned(), "3".to_owned()]);

    let missing = fixture.engine.flush("does-not-exist").await;
    assert!(matches!(missing, Err(SearchError::InvalidRequest(_))));
    fixture.cleanup().await;
}

/// Typesense 的导入按提交顺序逐行返回结果：类型冲突只让那一行失败，同批其他行不受影响，
/// 与 Meilisearch 整批 task 要么全succeeded要么全failed的语义不同。
#[tokio::test]
#[ignore = "requires KXED_TEST_SEARCH_TYPESENSE_URL pointing to a disposable Typesense instance"]
async fn batch_partial_failure() {
    let engine = engine();
    let index = random_index();
    engine.ensure_index(&schema(&index)).await.unwrap();
    // 先落一条文档，把 `views` 的自动类型锁定为整数。
    engine
        .upsert(
            &index,
            "seed",
            1,
            json!({"tenant_id": 1, "title": "a", "body": "b", "status": "draft", "views": 1}),
        )
        .await
        .unwrap();

    let ops = vec![
        IndexOperation::Upsert {
            key: "good".to_owned(),
            version: 1,
            document: json!({"tenant_id": 1, "title": "a", "body": "b", "status": "draft", "views": 2}),
        },
        IndexOperation::Upsert {
            key: "bad".to_owned(),
            version: 1,
            document: json!({"tenant_id": 1, "title": "a", "body": "b", "status": "draft", "views": "not-a-number"}),
        },
    ];
    let outcomes = engine.upsert_batch(&index, ops).await.unwrap();
    assert_eq!(outcomes.len(), 2);
    assert_eq!(outcomes[0], OperationOutcome::Applied);
    assert!(
        matches!(outcomes[1], OperationOutcome::Failed(_)),
        "{:?}",
        outcomes[1]
    );
    engine.delete_index(&index).await.unwrap();
}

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
    // 切换已生效而回包丢失时的重试：正在服务的集合不能作为旧集合返回。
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

/// 首次重建前业务直接写的是与别名同名的 collection；切换后它被移除，别名名下只剩新内容。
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
