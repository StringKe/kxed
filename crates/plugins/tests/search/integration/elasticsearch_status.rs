//! Elasticsearch 与 OpenSearch 对 HTTP 状态的分类：凭据类错误与已删除索引整批 `Unavailable`，探测到从未确认过的索引缺失逐条 `Failed`。
//! 用本地 stub 回包，不需要真实集群。

use crate::sync::import::seed;
use crate::sync::support::{Item, settings, sqlite};
use kxed_core::http::extract::State;
use kxed_core::http::response::{IntoResponse, Response};
use kxed_core::http::{Method, Router, StatusCode};
use kxed_plugins::search::sync::{ImportOptions, ImportState};
use kxed_plugins::search::{
    ElasticsearchEngine, ElasticsearchOptions, IndexOperation, IndexWriter, OperationOutcome,
    Search, SearchError, Searchable,
};
use serde_json::json;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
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
    tokio::spawn(async move { crate::serve_router(listener, app).await });
    ElasticsearchEngine::new(&url, ElasticsearchOptions::new()).unwrap()
}

fn ops() -> Vec<IndexOperation> {
    vec![IndexOperation::Upsert {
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

fn two_ops() -> Vec<IndexOperation> {
    let mut ops = ops();
    ops.push(IndexOperation::Delete {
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
        ops.push(IndexOperation::Upsert {
            key: key.into(),
            version: 1,
            document: json!({"title": "a"}),
        });
    }
    ops.push(IndexOperation::Delete {
        key: "5".into(),
        version: 1,
    });
    let outcomes = engine.upsert_batch("docs", ops).await.unwrap();
    assert!(
        matches!(
            outcomes.as_slice(),
            [
                OperationOutcome::Unavailable,
                OperationOutcome::Unavailable,
                OperationOutcome::Unavailable,
                OperationOutcome::Retryable(_),
                OperationOutcome::Applied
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
        matches!(outcomes.as_slice(), [OperationOutcome::Failed(_)]),
        "{outcomes:?}"
    );
}

/// 前 `kept` 次 bulk 照常写入，之后的 bulk 条目回 `index_not_found_exception`，HEAD 从此回 404：集群不自动建索引时索引被外部删除。
#[derive(Default)]
struct Deleted {
    kept: usize,
    heads: AtomicUsize,
    bulks: AtomicUsize,
    gone: AtomicBool,
}

async fn deleted_index(
    State(cluster): State<Arc<Deleted>>,
    method: Method,
    body: String,
) -> Response {
    let (status, reply) = if method == Method::HEAD {
        cluster.heads.fetch_add(1, Ordering::SeqCst);
        let status = if cluster.gone.load(Ordering::SeqCst) {
            StatusCode::NOT_FOUND
        } else {
            StatusCode::OK
        };
        (status, String::new())
    } else if method == Method::PUT {
        (StatusCode::OK, r#"{"acknowledged":true}"#.to_owned())
    } else if method == Method::GET {
        (
            StatusCode::OK,
            r#"{"version":{"number":"9.5.3"}}"#.to_owned(),
        )
    } else {
        let item = if cluster.bulks.fetch_add(1, Ordering::SeqCst) < cluster.kept {
            r#"{"index":{"status":201}}"#
        } else {
            cluster.gone.store(true, Ordering::SeqCst);
            r#"{"index":{"status":404,"error":{"type":"index_not_found_exception"}}}"#
        };
        let sent = body
            .lines()
            .filter(|line| line.contains("version_type"))
            .count();
        let items = vec![item; sent].join(",");
        (
            StatusCode::OK,
            format!(r#"{{"errors":true,"items":[{items}]}}"#),
        )
    };
    (status, [("content-type", "application/json")], reply).into_response()
}

async fn deleted_engine(kept: usize) -> (ElasticsearchEngine, Arc<Deleted>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let cluster = Arc::new(Deleted {
        kept,
        ..Deleted::default()
    });
    let app = Router::new()
        .fallback(deleted_index)
        .with_state(cluster.clone());
    tokio::spawn(async move { crate::serve_router(listener, app).await });
    let engine = ElasticsearchEngine::new(&url, ElasticsearchOptions::new()).unwrap();
    (engine, cluster)
}

/// 已确认的索引被外部删除：整批 `Unavailable` 不进 dead letter，下一次写入重新探测，探测到缺失仍是 `Unavailable` 而不是逐条 `Failed`。
#[tokio::test]
async fn a_bulk_item_on_a_deleted_index_is_unavailable_and_reprobes_it_on_the_next_write() {
    let (engine, cluster) = deleted_engine(0).await;
    for _ in 0..2 {
        assert_eq!(
            engine.upsert_batch("docs", ops()).await,
            Err(SearchError::Unavailable)
        );
    }
    assert_eq!(cluster.heads.load(Ordering::SeqCst), 2);
    assert_eq!(cluster.bulks.load(Ordering::SeqCst), 1);
}

/// 导入写过页之后索引被外部删除：用尽 `max_attempts` 后返回 `Unavailable`，不写 dead letter，断点停在上一页。
#[tokio::test]
async fn an_import_whose_index_is_deleted_midway_fails_without_dead_letters() {
    let fixture = sqlite().await;
    seed(&fixture, 1..=4).await;
    let (engine, cluster) = deleted_engine(1).await;
    let search = Search::new(engine, fixture.db.clone()).with_sync_settings(settings());
    let search = Arc::new(search);
    let error = search
        .import::<Item>(ImportOptions::default())
        .await
        .unwrap_err();
    assert_eq!(error, SearchError::Unavailable);
    assert_eq!(cluster.bulks.load(Ordering::SeqCst), 2);
    let status = search.sync_status(Item::INDEX).await.unwrap();
    assert_eq!(status.dead_letters, 0);
    let progress = status.import.unwrap();
    assert_eq!((progress.state, progress.rows), (ImportState::Running, 2));
    assert_eq!(progress.last_key.as_deref(), Some("2"));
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
    tokio::spawn(async move { crate::serve_router(listener, app).await });
    let options = ElasticsearchOptions::new().with_timeout(Duration::from_millis(500));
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
    let delete = vec![IndexOperation::Delete {
        key: "1".into(),
        version: 2,
    }];
    assert_eq!(
        engine.upsert_batch("docs", delete).await.unwrap(),
        [OperationOutcome::Applied]
    );
}
