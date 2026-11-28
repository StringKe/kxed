use crate::contract::support::Article;
use kxed_plugins::search::{
    Engine, IndexOperation, IndexWriter, MemoryEngine, OperationOutcome, Scope, SearchEngine,
    SearchRequest, Searchable, Total,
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

async fn upsert(engine: &MemoryEngine, version: u64) -> OperationOutcome {
    let document = json!({"tenant_id": 1, "title": "first"});
    let outcome = engine.upsert(Article::INDEX, "1", version, document);
    outcome.await.unwrap()
}

async fn delete(engine: &MemoryEngine, version: u64) -> OperationOutcome {
    engine.delete(Article::INDEX, "1", version).await.unwrap()
}

#[tokio::test]
async fn versions_discard_out_of_order_writes() {
    let engine = prepared().await;
    assert_eq!(upsert(&engine, 5).await, OperationOutcome::Applied);
    assert_eq!(upsert(&engine, 5).await, OperationOutcome::Ignored);
    assert_eq!(delete(&engine, 4).await, OperationOutcome::Ignored);
    assert_eq!(keys(&engine).await, ["1"]);

    assert_eq!(delete(&engine, 6).await, OperationOutcome::Applied);
    assert!(keys(&engine).await.is_empty());
    assert_eq!(upsert(&engine, 6).await, OperationOutcome::Ignored);
    assert_eq!(upsert(&engine, 7).await, OperationOutcome::Applied);
    assert_eq!(keys(&engine).await, ["1"]);
}

#[tokio::test]
async fn batches_report_one_outcome_per_operation() {
    let engine = prepared().await;
    let ops = vec![
        IndexOperation::Upsert {
            key: "1".to_owned(),
            version: 2,
            document: json!({"tenant_id": 1}),
        },
        IndexOperation::Upsert {
            key: "1".to_owned(),
            version: 1,
            document: json!({"tenant_id": 1}),
        },
        IndexOperation::Upsert {
            key: "2".to_owned(),
            version: 1,
            document: json!(["not", "an", "object"]),
        },
        IndexOperation::Delete {
            key: "3".to_owned(),
            version: 1,
        },
    ];
    let outcomes = engine.upsert_batch(Article::INDEX, ops).await.unwrap();
    assert_eq!(outcomes.len(), 4);
    assert_eq!(outcomes[0], OperationOutcome::Applied);
    assert_eq!(outcomes[1], OperationOutcome::Ignored);
    assert!(matches!(outcomes[2], OperationOutcome::Failed(_)));
    assert_eq!(outcomes[3], OperationOutcome::Applied);
    assert_eq!(keys(&engine).await, ["1"]);

    let missing = engine
        .upsert_batch(
            "missing",
            vec![IndexOperation::Delete {
                key: "1".to_owned(),
                version: 1,
            }],
        )
        .await
        .unwrap();
    assert!(matches!(missing[0], OperationOutcome::Failed(_)));
}

#[tokio::test]
async fn memory_caps_describe_the_engine() {
    let capabilities = MemoryEngine::new().capabilities();
    assert!(capabilities.relevance && capabilities.full_text && capabilities.external_versions);
    assert!(!capabilities.raw_sql);
    assert!(capabilities.max_batch_docs > 0 && capabilities.max_batch_bytes > 0);
    let unprepared = MemoryEngine::new();
    let request = SearchRequest::new(Scope::global());
    let missing = unprepared.search(&Article::schema(), &request).await;
    assert!(missing.is_err());
}
