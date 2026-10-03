//! Elasticsearch 检索与聚合回包的完整性与大小上限，用本地 stub 回包与记录请求，不需要真实集群。

use axum::extract::State;
use axum::http::{StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::Router;
use kxed_plugin_search::{
    ElasticsearchEngine, ElasticsearchOptions, IndexSchema, Scope, SearchEngine, SearchError,
    SearchRequest,
};
use std::sync::{Arc, Mutex};

const HITS: &str = r#""hits":{"total":{"value":0,"relation":"eq"},"hits":[]}"#;

/// 每个请求回 `status` 与 `body`，请求的路径与查询串记入 `log`。
#[derive(Clone)]
struct Stub {
    status: StatusCode,
    body: Arc<String>,
    log: Arc<Mutex<Vec<String>>>,
}

async fn reply(State(stub): State<Stub>, uri: Uri) -> Response {
    stub.log.lock().unwrap().push(uri.to_string());
    let body = stub.body.as_str().to_owned();
    (stub.status, [("content-type", "application/json")], body).into_response()
}

async fn engine(status: StatusCode, body: String) -> (ElasticsearchEngine, Stub) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let stub = Stub {
        status,
        body: Arc::new(body),
        log: Arc::default(),
    };
    let app = Router::new().fallback(reply).with_state(stub.clone());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let engine = ElasticsearchEngine::new(&url, ElasticsearchOptions::new()).unwrap();
    (engine, stub)
}

fn schema() -> IndexSchema {
    IndexSchema::new("docs", "docs", "id").searchable(["title"])
}

fn request() -> SearchRequest {
    SearchRequest::new(Scope::global()).text("a")
}

/// 成功回包超过 64 MiB 时按引擎错误返回，不整段读进内存。
#[tokio::test]
async fn an_oversized_success_reply_is_an_engine_error() {
    let padding = "x".repeat(64 * 1024 * 1024);
    let body = format!(r#"{{{HITS},"padding":"{padding}"}}"#);
    let (engine, _) = engine(StatusCode::OK, body).await;
    let error = engine.search(&schema(), &request()).await.unwrap_err();
    assert!(matches!(error, SearchError::Engine(_)), "{error:?}");
}

/// 超过 1 MiB 的错误回包不读正文，只按状态码分类：400 不再按正文细分为请求越界。
#[tokio::test]
async fn an_oversized_error_reply_is_classified_by_status_alone() {
    let padding = "x".repeat(2 * 1024 * 1024);
    let body = format!(r#"{{"error":"Result window is too large","padding":"{padding}"}}"#);
    let (engine, _) = engine(StatusCode::BAD_REQUEST, body.clone()).await;
    let error = engine.search(&schema(), &request()).await.unwrap_err();
    assert!(matches!(error, SearchError::Engine(_)), "{error:?}");

    let (engine, _) = engine(StatusCode::SERVICE_UNAVAILABLE, body).await;
    let error = engine.search(&schema(), &request()).await.unwrap_err();
    assert_eq!(error, SearchError::Unavailable);
}
