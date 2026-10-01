//! Meilisearch 管理类 task 的失败分类：机器类错误整批 `Unavailable`，其余只带错误码，不带引擎回包原文。
//! 用本地 stub 回包，不需要真实服务。
#![cfg(feature = "meilisearch")]

use axum::extract::State;
use axum::http::{Method, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::Router;
use kxed_plugin_search::{IndexSchema, IndexWriter, MeilisearchEngine, OpOutcome, SearchError};
use serde_json::json;
use std::time::Duration;

const SECRET: &str = "field value hunter2";

/// 每个写操作都受理为 task 1，task 1 以 `kind` 类型、`code` 错误码失败。
async fn reply(
    State((kind, code)): State<(&'static str, &'static str)>,
    method: Method,
    uri: Uri,
) -> Response {
    let body = if method != Method::GET {
        json!({"taskUid": 1})
    } else if uri.path() == "/tasks" {
        json!({"results": []})
    } else if uri.path() == "/tasks/1" {
        json!({
            "status": "failed",
            "error": {"code": code, "message": SECRET, "type": kind, "link": SECRET},
        })
    } else {
        json!({"uid": "docs", "primaryKey": "id"})
    };
    (
        StatusCode::ACCEPTED,
        [("content-type", "application/json")],
        body.to_string(),
    )
        .into_response()
}

async fn engine(kind: &'static str, code: &'static str) -> MeilisearchEngine {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let app = Router::new().fallback(reply).with_state((kind, code));
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    MeilisearchEngine::new(&url, "key", Duration::from_secs(5)).unwrap()
}

fn schema() -> IndexSchema {
    IndexSchema::new("docs", "docs", "id").searchable(["title"])
}

#[tokio::test]
async fn machine_task_failures_are_unavailable() {
    for kind in ["internal", "system"] {
        let engine = engine(kind, "no_space_left_on_device").await;
        let unavailable = Some(SearchError::Unavailable);
        assert_eq!(engine.ensure_index(&schema()).await.err(), unavailable);
        assert_eq!(engine.delete_index("docs").await.err(), unavailable);
        let swapped = engine.swap_alias("docs", "docs__1").await;
        assert_eq!(swapped.err(), unavailable, "{kind}");
    }
}

#[tokio::test]
async fn other_task_failures_carry_only_the_error_code() {
    let engine = engine("invalid_request", "invalid_settings_searchable_attributes").await;
    let expected = |operation: &str| {
        Some(SearchError::Engine(format!(
            "meilisearch {operation} task failed with code invalid_settings_searchable_attributes"
        )))
    };
    let ensured = engine.ensure_index(&schema()).await;
    assert_eq!(ensured.err(), expected("ensure_index"));
    let deleted = engine.delete_index("docs").await;
    assert_eq!(deleted.err(), expected("delete_index"));
    let swapped = engine.swap_alias("docs", "docs__1").await;
    assert_eq!(swapped.err(), expected("swap_alias"));
}

#[tokio::test]
async fn rejected_documents_keep_the_raw_reply_out_of_the_outcome() {
    let engine = engine("invalid_request", "invalid_document_fields").await;
    let outcome = engine
        .upsert("docs", "1", 1, json!({"title": "a"}))
        .await
        .unwrap();
    let reason = match outcome {
        OpOutcome::Failed(reason) => reason,
        other => panic!("expected a failed outcome, got {other:?}"),
    };
    assert!(reason.contains("invalid_document_fields"), "{reason}");
    assert!(!reason.contains("hunter2"), "{reason}");
}
