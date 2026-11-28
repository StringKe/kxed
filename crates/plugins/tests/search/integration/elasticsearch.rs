//! Elasticsearch 与 OpenSearch 专属行为：外部版本、bulk 逐条结果、别名切换与 standard 分词下的中文检索。
//! 用例需要 `KXED_TEST_SEARCH_ELASTICSEARCH_URL` 或 `KXED_TEST_SEARCH_OPENSEARCH_URL` 指向测试集群，每个用例使用随机索引前缀并在结束时删除自己的索引。

use kxed_plugins::search::{
    ElasticsearchOptions, Engine, IndexOperation, IndexSchema, IndexWriter, OperationOutcome,
    Refresh, Scope, SearchEngine, SearchError, SearchRequest, SortOrder,
};
use serde_json::json;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

const INDEX: &str = "docs";

fn options() -> ElasticsearchOptions {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let next = NEXT.fetch_add(1, Ordering::Relaxed);
    let prefix = format!("kxedt{}x{nanos}x{next}_", std::process::id());
    ElasticsearchOptions::new()
        .with_index_prefix(prefix)
        .with_refresh(Refresh::WaitFor)
        .with_max_batch(10, 1024 * 1024)
}

fn schema(index: &str) -> IndexSchema {
    IndexSchema::new(index, index, "id")
        .searchable(["title"])
        .filterable(["tenant_id"])
        .sortable(["rank"])
}

async fn keys<E: SearchEngine>(engine: &E, index: &str, text: &str) -> Vec<String> {
    let request = SearchRequest::new(Scope::global())
        .text(text)
        .sort("rank", SortOrder::Asc);
    engine.search(&schema(index), &request).await.unwrap().keys
}

async fn upsert<E: IndexWriter>(engine: &E, key: &str, version: u64) -> OperationOutcome {
    let document = json!({"tenant_id": 1, "title": "first", "rank": 1});
    engine.upsert(INDEX, key, version, document).await.unwrap()
}

async fn delete<E: IndexWriter>(engine: &E, key: &str, version: u64) -> OperationOutcome {
    engine.delete(INDEX, key, version).await.unwrap()
}

async fn out_of_order_versions_are_ignored<E: IndexWriter>(engine: &E) {
    let missing = engine
        .search(&schema(INDEX), &SearchRequest::new(Scope::global()))
        .await
        .unwrap_err();
    assert!(
        matches!(missing, SearchError::InvalidRequest(_)),
        "{missing}"
    );
    let unprepared = engine.upsert(INDEX, "1", 1, json!({"rank": 1})).await;
    assert!(matches!(unprepared, Err(SearchError::InvalidRequest(_))));

    engine.ensure_index(&schema(INDEX)).await.unwrap();
    engine.ensure_index(&schema(INDEX)).await.unwrap();
    assert_eq!(upsert(engine, "1", 5).await, OperationOutcome::Applied);
    assert_eq!(upsert(engine, "1", 5).await, OperationOutcome::Ignored);
    assert_eq!(upsert(engine, "1", 3).await, OperationOutcome::Ignored);
    assert_eq!(delete(engine, "1", 4).await, OperationOutcome::Ignored);
    assert_eq!(keys(engine, INDEX, "").await, ["1"]);

    assert_eq!(delete(engine, "1", 6).await, OperationOutcome::Applied);
    assert!(keys(engine, INDEX, "").await.is_empty());
    assert_eq!(upsert(engine, "1", 6).await, OperationOutcome::Ignored);
    assert_eq!(upsert(engine, "1", 7).await, OperationOutcome::Applied);
    assert_eq!(
        delete(engine, "never-written", 1).await,
        OperationOutcome::Applied
    );
    assert_eq!(keys(engine, INDEX, "first").await, ["1"]);
}

async fn bulk_reports_each_item<E: IndexWriter>(engine: &E) {
    engine.ensure_index(&schema(INDEX)).await.unwrap();
    assert_eq!(upsert(engine, "seed", 1).await, OperationOutcome::Applied);
    let upsert_op = |key: &str, version: u64, document| IndexOperation::Upsert {
        key: key.to_owned(),
        version,
        document,
    };
    let ops = vec![
        upsert_op("1", 2, json!({"tenant_id": 1, "title": "a", "rank": 2})),
        upsert_op("1", 1, json!({"tenant_id": 1, "title": "b", "rank": 3})),
        upsert_op("2", 1, json!(["not", "an", "object"])),
        upsert_op("3", 1, json!({"tenant_id": 1, "rank": "not a number"})),
        upsert_op("4", u64::MAX, json!({"tenant_id": 1, "rank": 4})),
        IndexOperation::Delete {
            key: "5".to_owned(),
            version: 1,
        },
    ];
    let outcomes = engine.upsert_batch(INDEX, ops).await.unwrap();
    assert_eq!(outcomes.len(), 6);
    assert_eq!(outcomes[0], OperationOutcome::Applied);
    assert_eq!(outcomes[1], OperationOutcome::Ignored);
    assert!(matches!(outcomes[2], OperationOutcome::Failed(_)));
    assert!(matches!(outcomes[3], OperationOutcome::Failed(_)));
    assert!(matches!(outcomes[4], OperationOutcome::Failed(_)));
    assert_eq!(outcomes[5], OperationOutcome::Applied);
    assert_eq!(keys(engine, INDEX, "").await, ["seed", "1"]);

    let oversized = (0..=engine.capabilities().max_batch_docs)
        .map(|n| IndexOperation::Delete {
            key: n.to_string(),
            version: 1,
        })
        .collect();
    let error = engine.upsert_batch(INDEX, oversized).await.unwrap_err();
    assert!(matches!(error, SearchError::InvalidRequest(_)), "{error}");

    let delete_op = vec![IndexOperation::Delete {
        key: "1".to_owned(),
        version: 9,
    }];
    let missing = engine.upsert_batch("missing", delete_op).await.unwrap();
    assert!(matches!(missing[0], OperationOutcome::Failed(_)));
}

async fn cjk_matches_with_the_standard_analyzer<E: IndexWriter>(engine: &E) {
    engine.ensure_index(&schema(INDEX)).await.unwrap();
    for (key, title, rank) in [("1", "全文搜索引擎", 1), ("2", "搜狗输入法", 2)] {
        let document = json!({"tenant_id": 1, "title": title, "rank": rank});
        let outcome = engine.upsert(INDEX, key, 1, document).await.unwrap();
        assert_eq!(outcome, OperationOutcome::Applied);
    }
    engine.flush(INDEX).await.unwrap();
    assert_eq!(keys(engine, INDEX, "搜索").await, ["1"]);
    assert_eq!(keys(engine, INDEX, "搜").await, ["1", "2"]);
    assert!(keys(engine, INDEX, "索狗").await.is_empty());
}

fn caps_describe_the_cluster<E: Engine>(engine: &E) {
    let capabilities = engine.capabilities();
    assert!(
        capabilities.relevance
            && capabilities.full_text
            && capabilities.filters
            && capabilities.external_versions
    );
    assert!(capabilities.raw_sql);
    assert_eq!(
        (capabilities.max_batch_docs, capabilities.max_batch_bytes),
        (10, 1024 * 1024)
    );
}

/// 别名切换是引擎的 inherent 方法，按具体类型逐个生成用例。
macro_rules! cluster_tests {
    ($module:ident, $engine:ident, $env:literal) => {
        mod $module {
            use super::*;
            use kxed_plugins::search::$engine;

            fn engine() -> $engine {
                let url = std::env::var($env).expect(concat!("set ", $env));
                $engine::new(&url, options()).unwrap()
            }

            #[tokio::test]
            #[ignore = "requires a test cluster URL, see the module docs"]
            async fn external_versions_ignore_out_of_order_writes() {
                let engine = engine();
                caps_describe_the_cluster(&engine);
                out_of_order_versions_are_ignored(&engine).await;
                engine.drop_index(INDEX).await.unwrap();
            }

            #[tokio::test]
            #[ignore = "requires a test cluster URL, see the module docs"]
            async fn bulk_writes_report_every_item_outcome() {
                let engine = engine();
                bulk_reports_each_item(&engine).await;
                engine.drop_index(INDEX).await.unwrap();
            }

            #[tokio::test]
            #[ignore = "requires a test cluster URL, see the module docs"]
            async fn chinese_text_matches_through_the_standard_analyzer() {
                let engine = engine();
                cjk_matches_with_the_standard_analyzer(&engine).await;
                engine.drop_index(INDEX).await.unwrap();
            }

            #[tokio::test]
            #[ignore = "requires a test cluster URL, see the module docs"]
            async fn alias_swap_moves_reads_to_the_new_index() {
                let engine = engine();
                for (index, key) in [("docs_v1", "a"), ("docs_v2", "b")] {
                    engine.ensure_index(&schema(index)).await.unwrap();
                    let document = json!({"tenant_id": 1, "title": key, "rank": 1});
                    let outcome = engine.upsert(index, key, 1, document).await.unwrap();
                    assert_eq!(outcome, OperationOutcome::Applied);
                }
                assert_eq!(engine.swap_alias(INDEX, "docs_v1").await.unwrap(), None);
                assert_eq!(keys(&engine, INDEX, "").await, ["a"]);
                let previous = engine.swap_alias(INDEX, "docs_v2").await.unwrap();
                assert_eq!(previous.as_deref(), Some("docs_v1"));
                assert_eq!(keys(&engine, INDEX, "").await, ["b"]);
                assert_eq!(
                    engine.swap_alias(INDEX, "docs_v2").await.unwrap(),
                    None
                );
                let target = engine.alias_target(INDEX).await.unwrap();
                assert_eq!(target.as_deref(), Some("docs_v2"));
                let missing = engine.swap_alias(INDEX, "docs_v3").await.unwrap_err();
                assert!(matches!(missing, SearchError::InvalidRequest(_)), "{missing}");
                engine.drop_index("docs_v1").await.unwrap();
                engine.drop_index("docs_v2").await.unwrap();
            }

            /// 首次重建时别名名已是 `ensure_index` 建出的具体索引，切换在同一请求里删除它。
            #[tokio::test]
            #[ignore = "requires a test cluster URL, see the module docs"]
            async fn alias_replaces_a_concrete_index() {
                let engine = engine();
                for (index, key) in [(INDEX, "old"), ("docs_v1", "new")] {
                    engine.ensure_index(&schema(index)).await.unwrap();
                    let document = json!({"tenant_id": 1, "title": key, "rank": 1});
                    engine.upsert(index, key, 1, document).await.unwrap();
                }
                let target = engine.alias_target(INDEX).await.unwrap();
                assert_eq!(target.as_deref(), Some(INDEX));
                let previous = engine.swap_alias(INDEX, "docs_v1").await.unwrap();
                assert_eq!(previous.as_deref(), Some(INDEX));
                assert_eq!(keys(&engine, INDEX, "").await, ["new"]);
                assert_eq!(engine.swap_alias(INDEX, "docs_v1").await.unwrap(), None);
                assert_eq!(keys(&engine, INDEX, "").await, ["new"]);
                engine.drop_index("docs_v1").await.unwrap();
            }
        }
    };
}

#[cfg(feature = "search-elasticsearch")]
cluster_tests!(
    elasticsearch,
    ElasticsearchEngine,
    "KXED_TEST_SEARCH_ELASTICSEARCH_URL"
);

#[cfg(feature = "search-opensearch")]
cluster_tests!(
    opensearch,
    OpenSearchEngine,
    "KXED_TEST_SEARCH_OPENSEARCH_URL"
);
