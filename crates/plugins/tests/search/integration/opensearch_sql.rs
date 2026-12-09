//! OpenSearch 原生 SQL 在集群默认 `plugins.query.size_limit`（10000）下的截断报告，需要 `KXED_TEST_SEARCH_OPENSEARCH_URL`。

use kxed_plugins::analytics::{AnalyticsEngine, RawQuery};
use kxed_plugins::search::{
    ElasticsearchOptions, FieldType, IndexOperation, IndexSchema, IndexWriter, OpenSearchEngine,
    Refresh,
};
use serde_json::json;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

const INDEX: &str = "rows";
const DOCS: u64 = 10_001;

async fn seeded() -> (OpenSearchEngine, String) {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let next = NEXT.fetch_add(1, Ordering::Relaxed);
    let prefix = format!("kxedsql{}x{nanos}x{next}_", std::process::id());
    let options = ElasticsearchOptions::new()
        .with_index_prefix(prefix.clone())
        .with_refresh(Refresh::WaitFor)
        .with_max_batch(1_000, 16 * 1024 * 1024);
    let url = std::env::var("KXED_TEST_SEARCH_OPENSEARCH_URL")
        .expect("set KXED_TEST_SEARCH_OPENSEARCH_URL");
    let engine = OpenSearchEngine::new(&url, options).unwrap();
    let schema = IndexSchema::new(INDEX, INDEX, "id")
        .filterable(["n"])
        .types([("n", FieldType::Int)]);
    engine.ensure_index(&schema).await.unwrap();
    let ops: Vec<IndexOperation> = (0..DOCS)
        .map(|n| IndexOperation::Upsert {
            key: n.to_string(),
            version: 1,
            document: json!({ "n": n }),
        })
        .collect();
    for batch in ops.chunks(1_000) {
        engine.upsert_batch(INDEX, batch.to_vec()).await.unwrap();
    }
    engine.flush(INDEX).await.unwrap();
    (engine, format!("{prefix}{INDEX}"))
}

#[tokio::test]
#[ignore = "requires KXED_TEST_SEARCH_OPENSEARCH_URL"]
async fn rows_cut_by_the_cluster_limit_are_reported_as_truncated() {
    let (engine, table) = seeded().await;

    let paged = RawQuery::new(format!("SELECT n FROM {table}")).limit(20_000);
    let paged = engine.raw(&paged).await.unwrap();
    assert_eq!(paged.rows.len(), DOCS as usize);
    assert!(!paged.truncated);

    let limited = RawQuery::new(format!("SELECT n FROM {table} LIMIT 20000")).limit(20_000);
    let limited = engine.raw(&limited).await.unwrap();
    assert!(limited.truncated, "{} rows", limited.rows.len());

    let grouped =
        RawQuery::new(format!("SELECT n, count(*) FROM {table} GROUP BY n")).limit(20_000);
    let grouped = engine.raw(&grouped).await.unwrap();
    assert!(grouped.truncated, "{} groups", grouped.rows.len());

    let small = RawQuery::new(format!("SELECT n FROM {table}")).limit(5);
    let small = engine.raw(&small).await.unwrap();
    assert_eq!(small.rows.len(), 5);
    assert!(small.truncated);

    let counted = RawQuery::new(format!("SELECT count(*) FROM {table}"));
    let counted = engine.raw(&counted).await.unwrap();
    assert_eq!(counted.rows.len(), 1);
    assert!(!counted.truncated);

    engine.drop_index(INDEX).await.unwrap();
}
