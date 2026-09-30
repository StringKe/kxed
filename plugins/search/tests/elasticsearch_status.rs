//! Elasticsearch 与 OpenSearch 对 HTTP 状态的分类：凭据类错误整批 `Unavailable`，索引缺失逐条 `Failed`。
//! 用本地 stub 回包，不需要真实集群。
#![cfg(feature = "elasticsearch")]

use axum::extract::State;
use axum::http::{Method, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Router;
use kxed_plugin_search::{
    ElasticsearchEngine, ElasticsearchOptions, IndexOp, IndexWriter, OpOutcome, SearchError,
};
use serde_json::json;

#[derive(Clone, Copy)]
struct Stub {
    head: u16,
    bulk: u16,
    bulk_body: &'static str,
}

async fn reply(State(stub): State<Stub>, method: Method) -> Response {
    let (status, body) = if method == Method::HEAD {
        (stub.head, "")
    } else {
        (stub.bulk, stub.bulk_body)
    };
    (
        StatusCode::from_u16(status).unwrap(),
        [("content-type", "application/json")],
        body.to_owned(),
    )
        .into_response()
}

async fn engine(stub: Stub) -> ElasticsearchEngine {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let app = Router::new().fallback(reply).with_state(stub);
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    ElasticsearchEngine::new(&url, ElasticsearchOptions::new()).unwrap()
}

fn ops() -> Vec<IndexOp> {
    vec![IndexOp::Upsert {
        key: "1".into(),
        version: 1,
        document: json!({"title": "a"}),
    }]
}

const NONE: &str = "";

#[tokio::test]
async fn unauthorized_and_forbidden_replies_are_unavailable_not_engine_errors() {
    for status in [401, 403] {
        let engine = engine(Stub {
            head: status,
            bulk: status,
            bulk_body: NONE,
        })
        .await;
        let error = engine.upsert_batch("docs", ops()).await.unwrap_err();
        assert_eq!(error, SearchError::Unavailable, "status {status}");
    }
}

#[tokio::test]
async fn a_denied_bulk_reply_is_unavailable_for_the_whole_batch() {
    let engine = engine(Stub {
        head: 200,
        bulk: 401,
        bulk_body: r#"{"error":"security_exception"}"#,
    })
    .await;
    assert_eq!(
        engine.upsert_batch("docs", ops()).await.unwrap_err(),
        SearchError::Unavailable
    );
}

#[tokio::test]
async fn a_bulk_item_denied_by_the_cluster_is_unavailable_not_a_dead_letter() {
    let body = r#"{"errors":true,"items":[{"index":{"status":403,"error":{"type":"security_exception"}}}]}"#;
    let engine = engine(Stub {
        head: 200,
        bulk: 200,
        bulk_body: body,
    })
    .await;
    assert_eq!(
        engine.upsert_batch("docs", ops()).await.unwrap_err(),
        SearchError::Unavailable
    );
}

#[tokio::test]
async fn a_missing_index_fails_each_operation_permanently() {
    let engine = engine(Stub {
        head: 404,
        bulk: 404,
        bulk_body: NONE,
    })
    .await;
    let outcomes = engine.upsert_batch("docs", ops()).await.unwrap();
    assert!(
        matches!(outcomes.as_slice(), [OpOutcome::Failed(_)]),
        "{outcomes:?}"
    );
}

#[tokio::test]
async fn deleting_an_absent_document_is_applied() {
    let body = r#"{"errors":false,"items":[{"delete":{"status":404,"result":"not_found"}}]}"#;
    let engine = engine(Stub {
        head: 200,
        bulk: 200,
        bulk_body: body,
    })
    .await;
    let delete = vec![IndexOp::Delete {
        key: "1".into(),
        version: 2,
    }];
    assert_eq!(
        engine.upsert_batch("docs", delete).await.unwrap(),
        [OpOutcome::Applied]
    );
}
