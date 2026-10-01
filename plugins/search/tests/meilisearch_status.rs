//! Meilisearch 管理类 task 的失败分类：机器类错误整批 `Unavailable`，其余只带错误码，不带引擎回包原文。
//! 用本地 stub 回包，不需要真实服务。
#![cfg(feature = "meilisearch")]

use axum::extract::State;
use axum::http::{Method, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::Router;
use kxed_plugin_search::{IndexSchema, IndexWriter, MeilisearchEngine, OpOutcome, SearchError};
use serde_json::json;
use std::sync::{Arc, Mutex};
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

type Log = Arc<Mutex<Vec<String>>>;

/// 每个写操作都受理为 task 7，task 7 永远停在 enqueued；非 GET 请求记为 `方法 路径?查询串`。
async fn stalled(State(log): State<Log>, method: Method, uri: Uri) -> Response {
    let body = if method != Method::GET {
        let query = uri.query().unwrap_or_default();
        log.lock()
            .unwrap()
            .push(format!("{method} {}?{query}", uri.path()));
        json!({"taskUid": 7})
    } else if uri.path() == "/tasks/7" {
        json!({"status": "enqueued"})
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

/// 文档写入的 task 等待超时：先尽力取消该 task 再返回 `Unavailable`，重投整批不会在队列里叠加旧 task。
#[tokio::test]
async fn a_timed_out_write_task_is_cancelled() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let log = Log::default();
    let app = Router::new().fallback(stalled).with_state(log.clone());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let engine = MeilisearchEngine::new(&url, "key", Duration::from_secs(5))
        .unwrap()
        .with_task_timeout(Duration::from_millis(100));
    for _ in 0..2 {
        let written = engine.upsert("docs", "1", 1, json!({"title": "a"})).await;
        assert_eq!(written, Err(SearchError::Unavailable));
    }
    let log = log.lock().unwrap().clone();
    let posts = log
        .iter()
        .filter(|line| line.starts_with("POST /indexes/docs/documents?"))
        .count();
    let cancels = log
        .iter()
        .filter(|line| *line == "POST /tasks/cancel?uids=7")
        .count();
    assert_eq!((posts, cancels), (2, 2), "{log:?}");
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
