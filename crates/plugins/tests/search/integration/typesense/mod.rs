mod alias;

use kxed_plugins::search::{
    FieldType, Filter, IndexOperation, IndexSchema, IndexWriter, OperationOutcome, Scope,
    SearchEngine, SearchError, SearchRequest, SortOrder, Total, TypesenseEngine,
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

pub(super) fn engine() -> TypesenseEngine {
    TypesenseEngine::new(&url(), &api_key(), Duration::from_secs(10)).unwrap()
}

pub(super) fn random_index() -> String {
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

pub(super) fn schema(index: &str) -> IndexSchema {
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

pub(super) fn tenant(id: i64) -> Scope {
    Scope::tenant("tenant_id", id)
}

pub(super) struct Fixture {
    pub(super) engine: TypesenseEngine,
    pub(super) index: String,
}

pub(super) async fn seed() -> Fixture {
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
    pub(super) async fn cleanup(self) {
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
            std::ops::Bound::Included(kxed_plugins::search::FilterValue::Int(15)),
            std::ops::Bound::Excluded(kxed_plugins::search::FilterValue::Int(30)),
        ))
        .sort("views", SortOrder::Asc);
    let hits = fixture.engine.search(&schema, &range).await.unwrap();
    assert_eq!(hits.keys, vec!["2".to_owned()]);

    let quoted = SearchRequest::new(tenant(1)).filter(Filter::eq("title", "Rust, (fast) engine"));
    let hits = fixture.engine.search(&schema, &quoted).await.unwrap();
    assert_eq!(hits.keys, vec!["3".to_owned()]);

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
    // 重复删除不存在的 id 保持幂等成功。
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

/// Typesense 导入按提交顺序逐条返回结果：类型不匹配的文档单独失败，同批其余合法文档正常写入。
#[tokio::test]
#[ignore = "requires KXED_TEST_SEARCH_TYPESENSE_URL pointing to a disposable Typesense instance"]
async fn batch_partial_failure() {
    let engine = engine();
    let index = random_index();
    engine.ensure_index(&schema(&index)).await.unwrap();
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
