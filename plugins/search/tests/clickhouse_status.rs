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

/// INSERT 按 `insert` 给出的状态与异常码失败，其余查询按正文返回列信息或空结果；查询串与正文分别记入日志。
#[derive(Clone)]
struct Stub {
    queries: Log,
    bodies: Log,
    insert: (StatusCode, &'static str),
}

async fn reply(State(stub): State<Stub>, uri: Uri, body: String) -> Response {
    let query = uri.query().unwrap_or_default().to_owned();
    stub.queries.lock().unwrap().push(query.clone());
    stub.bodies.lock().unwrap().push(body.clone());
    if query.contains("INSERT") {
        let (status, code) = stub.insert;
        let text = format!("Code: {code}. DB::Exception: scripted");
        return (status, [("x-clickhouse-exception-code", code)], text).into_response();
    }
    let text = if body.contains("system.columns") {
        COLUMNS
    } else {
        EMPTY
    };
    text.to_owned().into_response()
}

async fn engine_with(insert: (StatusCode, &'static str)) -> (ClickHouseEngine, Stub) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let stub = Stub {
        queries: Log::default(),
        bodies: Log::default(),
        insert,
    };
    let app = Router::new().fallback(reply).with_state(stub.clone());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (
        ClickHouseEngine::new(ClickHouseOptions::new(url)).unwrap(),
        stub,
    )
}

async fn engine() -> (ClickHouseEngine, Log) {
    let (engine, stub) = engine_with((StatusCode::INTERNAL_SERVER_ERROR, "252")).await;
    (engine, stub.queries)
}

fn ops() -> Vec<IndexOp> {
    vec![IndexOp::Upsert {
        key: "1".into(),
        version: 1,
        document: json!({"title": "a"}),
    }]
}

/// 节点过载的异常码是整批不可达：relay 按 `Unavailable` 退避，不把正常变更推进 dead letter。
#[tokio::test]
async fn an_overloaded_insert_is_unavailable_for_the_whole_batch() {
    let (engine, _) = engine().await;
    assert_eq!(
        engine.upsert_batch("docs", ops()).await.unwrap_err(),
        SearchError::Unavailable
    );
}

/// 磁盘写满（243 NOT_ENOUGH_SPACE）与写盘 IO 失败同样整批不可达，写满窗口内的变更与导入页不进 dead letter。
#[tokio::test]
async fn a_full_disk_insert_is_unavailable_for_the_whole_batch() {
    for code in ["243", "75", "204", "275", "294"] {
        let (engine, _) = engine_with((StatusCode::INSUFFICIENT_STORAGE, code)).await;
        let written = engine.upsert_batch("docs", ops()).await;
        assert_eq!(written, Err(SearchError::Unavailable), "{code}");
    }
}

/// 表在写入之间被删除（UNKNOWN_TABLE）：整批 `Unavailable`，并丢弃列缓存，下一次写入重新读表结构。
#[tokio::test]
async fn a_dropped_table_is_unavailable_and_forgets_its_columns() {
    let (engine, stub) = engine_with((StatusCode::NOT_FOUND, "60")).await;
    for _ in 0..2 {
        assert_eq!(
            engine.upsert_batch("docs", ops()).await.unwrap_err(),
            SearchError::Unavailable
        );
    }
    let bodies = stub.bodies.lock().unwrap().clone();
    let lookups = bodies
        .iter()
        .filter(|body| body.contains("system.columns"))
        .count();
    assert_eq!(lookups, 2, "{bodies:?}");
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
