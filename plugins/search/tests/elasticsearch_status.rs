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
use std::time::Duration;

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

fn two_ops() -> Vec<IndexOp> {
    let mut ops = ops();
    ops.push(IndexOp::Delete {
        key: "2".into(),
        version: 1,
    });
    ops
}

/// 每一条都是 429 或 5xx 是集群整体过载：整批 `Unavailable`，relay 不据此消耗 attempts。
#[tokio::test]
async fn a_bulk_where_every_item_is_overloaded_is_unavailable() {
    let body = r#"{"errors":true,"items":[{"index":{"status":429,"error":{"type":"es_rejected_execution_exception"}}},{"delete":{"status":503,"error":{"type":"unavailable_shards_exception"}}}]}"#;
    let engine = engine(Stub {
        head: 200,
        bulk: 200,
        bulk_body: body,
    })
    .await;
    assert_eq!(
        engine.upsert_batch("docs", two_ops()).await.unwrap_err(),
        SearchError::Unavailable
    );
}

/// 只有部分条目过载时这些条目逐条 `Unavailable`：relay 按不可达退避、不计 attempts，不在约三分钟后进 dead letter。
#[tokio::test]
async fn a_partially_overloaded_bulk_marks_overloaded_items_unavailable() {
    let items = [
        r#"{"index":{"status":429,"error":{"type":"es_rejected_execution_exception"}}}"#,
        r#"{"index":{"status":503,"error":{"type":"unavailable_shards_exception"}}}"#,
        r#"{"index":{"status":500,"error":{"type":"es_rejected_execution_exception"}}}"#,
        r#"{"index":{"status":500,"error":{"type":"exception"}}}"#,
        r#"{"delete":{"status":200,"result":"deleted"}}"#,
    ];
    let body = format!(r#"{{"errors":true,"items":[{}]}}"#, items.join(","));
    let engine = engine(Stub {
        head: 200,
        bulk: 200,
        bulk_body: Box::leak(body.into_boxed_str()),
    })
    .await;
    let mut ops = Vec::new();
    for key in ["1", "2", "3", "4"] {
        ops.push(IndexOp::Upsert {
            key: key.into(),
            version: 1,
            document: json!({"title": "a"}),
        });
    }
    ops.push(IndexOp::Delete {
        key: "5".into(),
        version: 1,
    });
    let outcomes = engine.upsert_batch("docs", ops).await.unwrap();
    assert!(
        matches!(
            outcomes.as_slice(),
            [
                OpOutcome::Unavailable,
                OpOutcome::Unavailable,
                OpOutcome::Unavailable,
                OpOutcome::Retryable(_),
                OpOutcome::Applied
            ]
        ),
        "{outcomes:?}"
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

/// 每个请求都在客户端超时以内回包，索引探测与 bulk 两个请求合计越过它。
async fn slow(method: Method) -> Response {
    tokio::time::sleep(Duration::from_millis(300)).await;
    let body = if method == Method::HEAD {
        ""
    } else {
        r#"{"errors":false,"items":[{"index":{"status":201}}]}"#
    };
    (StatusCode::OK, [("content-type", "application/json")], body).into_response()
}

/// 整次写入以 `timeout` 为界，多个请求合计越过它时返回 `Unavailable`，不越过同步配置校验过的单次写入期限。
#[tokio::test]
async fn a_batch_whose_requests_together_outlast_the_timeout_is_unavailable() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let app = Router::new().fallback(slow);
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let options = ElasticsearchOptions::new().timeout(Duration::from_millis(500));
    let engine = ElasticsearchEngine::new(&url, options).unwrap();
    assert_eq!(
        engine.upsert_batch("docs", ops()).await,
        Err(SearchError::Unavailable)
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
