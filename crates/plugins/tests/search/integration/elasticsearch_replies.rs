//! Elasticsearch 检索与聚合回包的分片完整性与大小上限，用本地 stub 回包与记录请求，不需要真实集群。

use kxed_core::http::extract::State;
use kxed_core::http::response::{IntoResponse, Response};
use kxed_core::http::{Router, StatusCode, Uri};
use kxed_plugins::analytics::{AnalyticsEngine, AnalyticsQuery, Dimension, Metric};
use kxed_plugins::search::{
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
    tokio::spawn(async move { crate::serve_router(listener, app).await });
    let engine = ElasticsearchEngine::new(&url, ElasticsearchOptions::new()).unwrap();
    (engine, stub)
}

fn schema() -> IndexSchema {
    IndexSchema::new("docs", "docs", "id").searchable(["title"])
}

fn request() -> SearchRequest {
    SearchRequest::new(Scope::global()).text("a")
}

/// 检索与聚合都要求集群不返回部分结果；回包仍是 200 加分片失败时按不可达返回，不把缺分片的总数、hits 与分组当作完整结果。
#[tokio::test]
async fn a_reply_with_failed_shards_is_unavailable() {
    let body = format!(r#"{{"_shards":{{"total":2,"successful":1,"failed":1}},{HITS}}}"#);
    let (engine, stub) = engine(StatusCode::OK, body).await;
    assert_eq!(
        engine.search(&schema(), &request()).await,
        Err(SearchError::Unavailable)
    );
    let schema = schema().aggregatable(["tag"]);
    let total = AnalyticsQuery::new(schema.clone(), Scope::global()).metric(Metric::Count);
    assert_eq!(engine.analyze(&total).await, Err(SearchError::Unavailable));
    let grouped = AnalyticsQuery::new(schema, Scope::global())
        .group_by(Dimension::field("tag"))
        .metric(Metric::Count);
    assert_eq!(
        engine.analyze(&grouped).await,
        Err(SearchError::Unavailable)
    );
    let log = stub.log.lock().unwrap().clone();
    assert_eq!(log.len(), 3, "{log:?}");
    assert!(
        log.iter()
            .all(|uri| uri == "/docs/_search?allow_partial_search_results=false"),
        "{log:?}"
    );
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

/// 超过 1 MiB 的错误回包不读正文，仅按 HTTP 状态码分类，400 直接归为一般请求错误而非越界。
#[tokio::test]
async fn an_oversized_error_reply_is_classified_by_status_alone() {
    let padding = "x".repeat(2 * 1024 * 1024);
    let body = format!(r#"{{"error":"Result window is too large","padding":"{padding}"}}"#);
    let (rejecting, _) = engine(StatusCode::BAD_REQUEST, body.clone()).await;
    let error = rejecting.search(&schema(), &request()).await.unwrap_err();
    assert!(matches!(error, SearchError::Engine(_)), "{error:?}");

    let (unavailable, _) = engine(StatusCode::SERVICE_UNAVAILABLE, body).await;
    let error = unavailable.search(&schema(), &request()).await.unwrap_err();
    assert_eq!(error, SearchError::Unavailable);
}
