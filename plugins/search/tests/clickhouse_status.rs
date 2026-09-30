//! ClickHouse 的请求设置与过载分类，用本地 stub 回包与记录请求，不需要真实服务器。
#![cfg(feature = "clickhouse")]

use axum::extract::State;
use axum::http::{StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::Router;
use kxed_plugin_search::{
    AnalyticsEngine, ClickHouseEngine, ClickHouseOptions, IndexOp, IndexSchema, IndexWriter,
    RawQuery, Scope, SearchEngine, SearchError, SearchRequest,
};
use serde_json::json;
use std::sync::{Arc, Mutex};

type Log = Arc<Mutex<Vec<String>>>;

const COLUMNS: &str = r#"{"meta":[{"name":"name","type":"String"},{"name":"type","type":"String"}],"data":[["_key","String"],["_version","UInt64"],["_deleted","UInt8"],["title","String"]]}"#;
const EMPTY: &str = r#"{"meta":[{"name":"x","type":"String"}],"data":[]}"#;

/// INSERT 回 252（too many parts），其余查询按正文返回列信息或空结果；每个请求的查询串都记入日志。
async fn reply(State(log): State<Log>, uri: Uri, body: String) -> Response {
    let query = uri.query().unwrap_or_default().to_owned();
    log.lock().unwrap().push(query.clone());
    if query.contains("INSERT") {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            [("x-clickhouse-exception-code", "252")],
            "Code: 252. DB::Exception: Too many parts".to_owned(),
        )
            .into_response();
    }
    let text = if body.contains("system.columns") {
        COLUMNS
    } else {
        EMPTY
    };
    text.to_owned().into_response()
}

async fn engine() -> (ClickHouseEngine, Log) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let log = Log::default();
    let app = Router::new().fallback(reply).with_state(log.clone());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (
        ClickHouseEngine::new(ClickHouseOptions::new(url)).unwrap(),
        log,
    )
}

/// 节点过载的异常码是整批不可达：relay 按 `Unavailable` 退避，不把正常变更推进 dead letter。
#[tokio::test]
async fn an_overloaded_insert_is_unavailable_for_the_whole_batch() {
    let (engine, _) = engine().await;
    let ops = vec![IndexOp::Upsert {
        key: "1".into(),
        version: 1,
        document: json!({"title": "a"}),
    }];
    assert_eq!(
        engine.upsert_batch("docs", ops).await.unwrap_err(),
        SearchError::Unavailable
    );
}

/// 查询带服务端执行上限，只读查询在客户端断开时由服务端取消。
#[tokio::test]
async fn queries_carry_a_server_side_time_limit_and_cancel_on_disconnect() {
    let (engine, log) = engine().await;
    let schema = IndexSchema::new("docs", "unused", "id").searchable(["title"]);
    let request = SearchRequest::new(Scope::global()).text("a");
    assert!(engine
        .search(&schema, &request)
        .await
        .unwrap()
        .keys
        .is_empty());
    engine.raw(&RawQuery::new("SELECT 1")).await.unwrap();

    let queries = log.lock().unwrap().clone();
    assert_eq!(queries.len(), 2, "{queries:?}");
    for (query, readonly) in queries.iter().zip(["readonly=2", "readonly=1"]) {
        let pairs: Vec<&str> = query.split('&').collect();
        assert!(pairs.contains(&"max_execution_time=10"), "{query}");
        assert!(
            pairs.contains(&"cancel_http_readonly_queries_on_client_close=1"),
            "{query}"
        );
        assert!(pairs.contains(&readonly), "{query}");
    }
}
