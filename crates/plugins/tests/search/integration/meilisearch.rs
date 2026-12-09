use kxed_plugins::analytics::{AnalyticsEngine, AnalyticsQuery, Comparison, Dimension, Metric};
use kxed_plugins::search::{
    Filter, IndexOperation, IndexSchema, IndexWriter, MeilisearchEngine, OperationOutcome, Scope,
    SearchEngine, SearchError, SearchRequest, SortOrder, Total,
};
use serde_json::json;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

fn url() -> String {
    std::env::var("KXED_TEST_SEARCH_MEILISEARCH_URL").expect("set KXED_TEST_SEARCH_MEILISEARCH_URL")
}

fn api_key() -> String {
    std::env::var("KXED_TEST_SEARCH_MEILISEARCH_KEY").unwrap_or_default()
}

fn engine() -> MeilisearchEngine {
    MeilisearchEngine::new(&url(), &api_key(), Duration::from_secs(10)).unwrap()
}

fn random_index() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let next = NEXT.fetch_add(1, Ordering::Relaxed);
    format!("kxed_search_meili_{}_{nanos}_{next}", std::process::id())
}

fn schema(index: &str) -> IndexSchema {
    IndexSchema::new(index, index, "id")
        .searchable(["title", "body"])
        .filterable(["tenant_id", "status", "views", "title"])
        .sortable(["views"])
        .aggregatable(["status", "views"])
}

/// 建索引、灌入固定数据集；`Drop` 不能是 async，测试结束前显式调用 `cleanup`。
struct Fixture {
    engine: MeilisearchEngine,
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
            document: json!({"tenant_id": 1, "title": "Rust pagination", "body": "offset limit", "status": "published", "views": 30}),
        },
        IndexOperation::Upsert {
            key: "4".to_owned(),
            version: 1,
            document: json!({"tenant_id": 2, "title": "Rust tenants", "body": "isolation", "status": "published", "views": 40}),
        },
        IndexOperation::Upsert {
            key: "5".to_owned(),
            version: 1,
            document: json!({"tenant_id": 1, "title": "he said \"go\" via C:\\path", "body": "quote and backslash", "status": "draft", "views": 50}),
        },
    ];
    let outcomes = engine.upsert_batch(&index, ops).await.unwrap();
    assert_eq!(outcomes, vec![OperationOutcome::Applied; 5]);
    engine.flush(&index).await.unwrap();
    Fixture { engine, index }
}

impl Fixture {
    async fn cleanup(self) {
        self.engine.delete_index(&self.index).await.unwrap();
    }
}

fn tenant(id: i64) -> Scope {
    Scope::tenant("tenant_id", id)
}

#[tokio::test]
#[ignore = "requires KXED_TEST_SEARCH_MEILISEARCH_URL pointing to a disposable Meilisearch instance"]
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
#[ignore = "requires KXED_TEST_SEARCH_MEILISEARCH_URL pointing to a disposable Meilisearch instance"]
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
            std::ops::Bound::Included(kxed_plugins::search::FilterValue::Int(15)),
            std::ops::Bound::Excluded(kxed_plugins::search::FilterValue::Int(30)),
        ))
        .sort("views", SortOrder::Asc);
    let hits = fixture.engine.search(&schema, &range).await.unwrap();
    assert_eq!(hits.keys, vec!["2".to_owned()]);

    // 值里带双引号和反斜杠，命中 filter.rs 的转义路径而不是拼出无效或语义错误的 filter 表达式。
    let quoted =
        SearchRequest::new(tenant(1)).filter(Filter::eq("title", "he said \"go\" via C:\\path"));
    let hits = fixture.engine.search(&schema, &quoted).await.unwrap();
    assert_eq!(hits.keys, vec!["5".to_owned()]);
    fixture.cleanup().await;
}

#[tokio::test]
#[ignore = "requires KXED_TEST_SEARCH_MEILISEARCH_URL pointing to a disposable Meilisearch instance"]
async fn delete_and_missing_index() {
    let fixture = seed().await;
    let outcome = fixture.engine.delete(&fixture.index, "1", 2).await.unwrap();
    assert_eq!(outcome, OperationOutcome::Applied);
    fixture.engine.flush(&fixture.index).await.unwrap();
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

    let missing = fixture
        .engine
        .upsert("does-not-exist", "1", 1, json!({}))
        .await;
    assert!(matches!(missing, Err(SearchError::InvalidRequest(_))));
    fixture.cleanup().await;
}

/// Meilisearch 的 primary key 值只能是字母数字、连字符与下划线；带空格的 key 让整个 task 失败。
/// 引擎把失败的批次对半重投，只有坏文档记 Failed，同批的合法文档照常写入。
#[tokio::test]
#[ignore = "requires KXED_TEST_SEARCH_MEILISEARCH_URL pointing to a disposable Meilisearch instance"]
async fn an_invalid_document_fails_alone_and_the_rest_of_the_batch_is_written() {
    let engine = engine();
    let index = random_index();
    engine.ensure_index(&schema(&index)).await.unwrap();
    let ops = vec![
        IndexOperation::Upsert {
            key: "ok-1".to_owned(),
            version: 1,
            document: json!({"tenant_id": 1, "title": "a", "body": "b", "status": "draft", "views": 1}),
        },
        IndexOperation::Upsert {
            key: "invalid id".to_owned(),
            version: 1,
            document: json!({"tenant_id": 1, "title": "a", "body": "b", "status": "draft", "views": 1}),
        },
    ];
    let outcomes = engine.upsert_batch(&index, ops).await.unwrap();
    assert!(
        matches!(
            outcomes.as_slice(),
            [OperationOutcome::Applied, OperationOutcome::Failed(_)]
        ),
        "{outcomes:?}"
    );
    engine.flush(&index).await.unwrap();
    let written = engine
        .search(&schema(&index), &SearchRequest::new(tenant(1)))
        .await
        .unwrap();
    assert_eq!(written.keys, vec!["ok-1".to_owned()]);
    engine.delete_index(&index).await.unwrap();
}

/// 文档里的数值主键保持数值类型，按主键排序是数值序而不是字符串序。
#[tokio::test]
#[ignore = "requires KXED_TEST_SEARCH_MEILISEARCH_URL pointing to a disposable Meilisearch instance"]
async fn numeric_keys_keep_their_type() {
    let engine = engine();
    let index = random_index();
    let schema = IndexSchema::new(&index, &index, "id")
        .filterable(["id"])
        .sortable(["id"]);
    engine.ensure_index(&schema).await.unwrap();
    let ops = [2, 10, 9]
        .map(|id| IndexOperation::Upsert {
            key: id.to_string(),
            version: 1,
            document: json!({"id": id}),
        })
        .to_vec();
    engine.upsert_batch(&index, ops).await.unwrap();
    let request = SearchRequest::new(Scope::global()).sort("id", SortOrder::Asc);
    let hits = engine.search(&schema, &request).await.unwrap();
    assert_eq!(hits.keys, ["2", "9", "10"]);
    engine.delete_index(&index).await.unwrap();
}

#[tokio::test]
#[ignore = "requires KXED_TEST_SEARCH_MEILISEARCH_URL pointing to a disposable Meilisearch instance"]
async fn swap_alias_exchanges_content() {
    let engine = engine();
    let alias = random_index();
    let physical = random_index();
    engine.ensure_index(&schema(&alias)).await.unwrap();
    engine.ensure_index(&schema(&physical)).await.unwrap();
    engine
        .upsert(
            &physical,
            "9",
            1,
            json!({"tenant_id": 1, "title": "fresh", "body": "b", "status": "draft", "views": 1}),
        )
        .await
        .unwrap();
    engine.flush(&physical).await.unwrap();

    let previous = engine.swap_alias(&alias, &physical).await.unwrap();
    assert_eq!(previous.as_deref(), Some(physical.as_str()));
    // 重建在互换后、记录完成前中断并重跑时，对同一对索引的重复互换保持幂等。
    let again = engine.swap_alias(&alias, &physical).await.unwrap();
    assert_eq!(again.as_deref(), Some(physical.as_str()));

    let schema_alias = schema(&alias);
    let hits = engine
        .search(
            &schema_alias,
            &SearchRequest::new(Scope::global()).text("fresh"),
        )
        .await
        .unwrap();
    assert_eq!(hits.keys, vec!["9".to_owned()]);

    // 别名还不存在时先建空索引再互换，`physical` 随后变成空索引，由调用方删除。
    let brand_new = random_index();
    let first = engine.swap_alias(&brand_new, &alias).await.unwrap();
    assert_eq!(first.as_deref(), Some(alias.as_str()));
    let hits = engine
        .search(
            &schema(&brand_new),
            &SearchRequest::new(Scope::global()).text("fresh"),
        )
        .await
        .unwrap();
    assert_eq!(hits.keys, vec!["9".to_owned()]);
    engine
        .upsert(
            &brand_new,
            "10",
            2,
            json!({"tenant_id": 1, "title": "later", "body": "b", "status": "draft", "views": 2}),
        )
        .await
        .unwrap();

    engine.delete_index(&brand_new).await.unwrap();
    engine.delete_index(&alias).await.unwrap();
    engine.delete_index(&physical).await.unwrap();
}

#[tokio::test]
#[ignore = "requires KXED_TEST_SEARCH_MEILISEARCH_URL pointing to a disposable Meilisearch instance"]
async fn analytics_grouped_count_and_unsupported() {
    let fixture = seed().await;
    let query = AnalyticsQuery::new(schema(&fixture.index), tenant(1))
        .group_by(Dimension::field("status"))
        .metric(Metric::Count);
    let rows = fixture.engine.analyze(&query).await.unwrap();
    assert_eq!(
        rows.rows,
        vec![
            vec![json!("draft"), json!(2)],
            vec![json!("published"), json!(2)]
        ]
    );

    for unsupported in [
        AnalyticsQuery::new(schema(&fixture.index), tenant(1))
            .metric(Metric::Sum("views".to_owned())),
        AnalyticsQuery::new(schema(&fixture.index), tenant(1)).metric(Metric::Count),
        AnalyticsQuery::new(schema(&fixture.index), tenant(1))
            .group_by(Dimension::field("status"))
            .metric(Metric::Count)
            .having(Metric::Count, Comparison::Gte, 1.0),
    ] {
        let error = fixture.engine.analyze(&unsupported).await.unwrap_err();
        assert!(matches!(error, SearchError::Unsupported(_)), "{error}");
    }
    fixture.cleanup().await;
}
