//! Elasticsearch `_sql` 的 cursor 释放：翻页出错时补发关闭，关闭失败仍返回已取到的行。用本地 stub 回包。
#![cfg(feature = "elasticsearch")]

use axum::extract::State;
use axum::http::{StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::Router;
use kxed_plugin_search::{
    AnalyticsEngine, ElasticsearchEngine, ElasticsearchOptions, RawQuery, SearchError,
};
use serde_json::json;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// 首页返回 `rows` 行与 cursor `c1`；带 cursor 的翻页回 500；`_sql/close` 回 `close` 状态并记下正文。
#[derive(Clone)]
struct Stub {
    rows: usize,
    close: StatusCode,
    closed: Arc<Mutex<Vec<String>>>,
}

async fn reply(State(stub): State<Stub>, uri: Uri, body: String) -> Response {
    if uri.path() == "/_sql/close" {
        stub.closed.lock().unwrap().push(body);
        return (stub.close, "{}").into_response();
    }
    if body.contains("\"cursor\"") {
        return (StatusCode::INTERNAL_SERVER_ERROR, "{}").into_response();
    }
    let rows: Vec<_> = (0..stub.rows).map(|row| json!([row])).collect();
    let page = json!({"columns": [{"name": "n"}], "rows": rows, "cursor": "c1"});
    (
        StatusCode::OK,
        [("content-type", "application/json")],
        page.to_string(),
    )
        .into_response()
}

async fn engine(rows: usize, close: StatusCode) -> (ElasticsearchEngine, Stub) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let stub = Stub {
        rows,
        close,
        closed: Arc::default(),
    };
    let app = Router::new().fallback(reply).with_state(stub.clone());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let engine = ElasticsearchEngine::new(&url, ElasticsearchOptions::new()).unwrap();
    (engine, stub)
}

#[tokio::test]
async fn a_failed_page_still_closes_the_open_cursor() {
    let (engine, stub) = engine(1, StatusCode::OK).await;
    let query = RawQuery::new("SELECT n FROM docs").limit(10);
    assert_eq!(engine.raw(&query).await, Err(SearchError::Unavailable));
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        let closed = stub.closed.lock().unwrap().clone();
        if !closed.is_empty() {
            assert_eq!(closed.len(), 1, "{closed:?}");
            assert!(closed[0].contains("c1"), "{closed:?}");
            break;
        }
        assert!(Instant::now() < deadline, "the cursor was not closed");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test]
async fn a_failed_close_keeps_the_rows_already_fetched() {
    let (engine, stub) = engine(3, StatusCode::INTERNAL_SERVER_ERROR).await;
    let query = RawQuery::new("SELECT n FROM docs").limit(2);
    let rows = engine.raw(&query).await.unwrap();
    assert_eq!(rows.rows, [vec![json!(0)], vec![json!(1)]]);
    assert!(rows.truncated);
    assert_eq!(stub.closed.lock().unwrap().len(), 1);
}
