use crate::contract::fixture::Article;
use kxed_plugin_search::{
    Engine, IndexOp, IndexWriter, MemoryEngine, OpOutcome, Scope, SearchEngine, SearchRequest,
    Searchable, Total,
};
use serde_json::json;

async fn prepared() -> MemoryEngine {
    let engine = MemoryEngine::new();
    engine.ensure_index(&Article::schema()).await.unwrap();
    engine
}

async fn keys(engine: &MemoryEngine) -> Vec<String> {
    let request = SearchRequest::new(Scope::global());
    let hits = engine.search(&Article::schema(), &request).await.unwrap();
    assert_eq!(hits.total, Total::Exact(hits.keys.len() as u64));
    hits.keys
}

async fn upsert(engine: &MemoryEngine, version: u64) -> OpOutcome {
    let document = json!({"tenant_id": 1, "title": "first"});
    let outcome = engine.upsert(Article::INDEX, "1", version, document);
    outcome.await.unwrap()
}

async fn delete(engine: &MemoryEngine, version: u64) -> OpOutcome {
    engine.delete(Article::INDEX, "1", version).await.unwrap()
}

#[tokio::test]
async fn versions_discard_out_of_order_writes() {
    let engine = prepared().await;
    assert_eq!(upsert(&engine, 5).await, OpOutcome::Applied);
    assert_eq!(upsert(&engine, 5).await, OpOutcome::Ignored);
    assert_eq!(delete(&engine, 4).await, OpOutcome::Ignored);
    assert_eq!(keys(&engine).await, ["1"]);

    assert_eq!(delete(&engine, 6).await, OpOutcome::Applied);
    assert!(keys(&engine).await.is_empty());
    assert_eq!(upsert(&engine, 6).await, OpOutcome::Ignored);
    assert_eq!(upsert(&engine, 7).await, OpOutcome::Applied);
    assert_eq!(keys(&engine).await, ["1"]);
}

#[tokio::test]
async fn batches_report_one_outcome_per_operation() {
    let engine = prepared().await;
    let ops = vec![
        IndexOp::Upsert {
            key: "1".to_owned(),
            version: 2,
            document: json!({"tenant_id": 1}),
        },
        IndexOp::Upsert {
            key: "1".to_owned(),
            version: 1,
            document: json!({"tenant_id": 1}),
        },
        IndexOp::Upsert {
            key: "2".to_owned(),
            version: 1,
            document: json!(["not", "an", "object"]),
        },
        IndexOp::Delete {
            key: "3".to_owned(),
            version: 1,
        },
    ];
    let outcomes = engine.upsert_batch(Article::INDEX, ops).await.unwrap();
    assert_eq!(outcomes.len(), 4);
    assert_eq!(outcomes[0], OpOutcome::Applied);
    assert_eq!(outcomes[1], OpOutcome::Ignored);
    assert!(matches!(outcomes[2], OpOutcome::Failed(_)));
    assert_eq!(outcomes[3], OpOutcome::Applied);
    assert_eq!(keys(&engine).await, ["1"]);

    let missing = engine
        .upsert_batch(
            "missing",
            vec![IndexOp::Delete {
                key: "1".to_owned(),
                version: 1,
            }],
        )
        .await
        .unwrap();
    assert!(matches!(missing[0], OpOutcome::Failed(_)));
}

#[tokio::test]
async fn memory_caps_describe_the_engine() {
    let caps = MemoryEngine::new().caps();
    assert!(caps.relevance && caps.full_text && caps.external_versions);
    assert!(!caps.raw_sql);
    assert!(caps.max_batch_docs > 0 && caps.max_batch_bytes > 0);
    let unprepared = MemoryEngine::new();
    let request = SearchRequest::new(Scope::global());
    let missing = unprepared.search(&Article::schema(), &request).await;
    assert!(missing.is_err());
}
