use super::MemoryEngine;
use crate::search::{
    Filter, IndexSchema, IndexWriter, OperationOutcome, Scope, SearchEngine, SearchRequest,
    SortOrder, Total,
};
use serde_json::json;

fn schema() -> IndexSchema {
    IndexSchema::new("docs", "docs", "id")
        .searchable(["title", "tags"])
        .filterable(["status"])
        .sortable(["views"])
}

#[tokio::test]
async fn inverted_index_handles_upsert_overwrite_delete_and_stale_versions() {
    let engine = MemoryEngine::new();
    let s = schema();
    engine.ensure_index(&s).await.unwrap();
    engine
        .upsert(
            "docs",
            "1",
            1,
            json!({"title": "Rust engine", "status": "ok", "views": 10}),
        )
        .await
        .unwrap();
    engine
        .upsert(
            "docs",
            "2",
            1,
            json!({"title": "Rust rust search", "status": "ok", "views": 5}),
        )
        .await
        .unwrap();
    let hits = engine
        .search(
            &s,
            &SearchRequest::new(Scope::global())
                .text("rust")
                .page(0, 10),
        )
        .await
        .unwrap();
    assert_eq!(hits.keys, vec!["2", "1"]);
    assert_eq!(hits.total, Total::Exact(2));

    // 低版本写入被忽略，倒排表保持不变。
    assert_eq!(
        engine
            .upsert("docs", "2", 1, json!({"title": "Go"}))
            .await
            .unwrap(),
        OperationOutcome::Ignored
    );
    // 覆盖写入清除旧词项并写入新词项。
    assert_eq!(
        engine
            .upsert("docs", "2", 2, json!({"title": "Go backend"}))
            .await
            .unwrap(),
        OperationOutcome::Applied
    );
    let hits = engine
        .search(
            &s,
            &SearchRequest::new(Scope::global())
                .text("rust")
                .page(0, 10),
        )
        .await
        .unwrap();
    assert_eq!(hits.keys, vec!["1"]);

    // 删除写墓碑并移除倒排项。
    engine.delete("docs", "1", 2).await.unwrap();
    let hits = engine
        .search(
            &s,
            &SearchRequest::new(Scope::global())
                .text("rust")
                .page(0, 10),
        )
        .await
        .unwrap();
    assert!(hits.keys.is_empty());
    assert_eq!(hits.total, Total::Exact(0));
}

#[tokio::test]
async fn repeated_terms_cjk_integer_tiebreak_and_schema_rebuild_match_contract() {
    let engine = MemoryEngine::new();
    let s = schema();
    engine.ensure_index(&s).await.unwrap();
    engine
        .upsert(
            "docs",
            "10",
            1,
            json!({"title": "中文检索", "tags": ["rust"], "status": "a", "views": 1}),
        )
        .await
        .unwrap();
    engine
        .upsert(
            "docs",
            "2",
            1,
            json!({"title": "中文检索", "tags": ["rust"], "status": "a", "views": 1}),
        )
        .await
        .unwrap();
    let hits = engine
        .search(
            &s,
            &SearchRequest::new(Scope::global())
                .text("中 文 rust rust")
                .filter(Filter::eq("status", "a"))
                .sort("views", SortOrder::Desc)
                .page(0, 10),
        )
        .await
        .unwrap();
    // 整数主键按数值 2 < 10 排序。
    assert_eq!(hits.keys, vec!["2", "10"]);

    // 更改 searchable 字段后重建倒排表。
    let narrowed = IndexSchema::new("docs", "docs", "id").searchable(["title"]);
    engine.ensure_index(&narrowed).await.unwrap();
    let hits = engine
        .search(
            &narrowed,
            &SearchRequest::new(Scope::global())
                .text("rust")
                .page(0, 10),
        )
        .await
        .unwrap();
    assert!(hits.keys.is_empty());
}
