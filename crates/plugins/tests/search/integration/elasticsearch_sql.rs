//! Elasticsearch `_sql` 的 cursor 释放与翻页上限：翻页出错时补发关闭，关闭失败仍返回已取到的行，cursor 不推进或页数越限时按引擎错误返回。用本地 stub 回包。

use kxed_core::http::extract::State;
use kxed_core::http::response::{IntoResponse, Response};
use kxed_core::http::{Router, StatusCode, Uri};
use kxed_plugins::analytics::{AnalyticsEngine, RawQuery};
use kxed_plugins::search::{ElasticsearchEngine, ElasticsearchOptions, SearchError};
use serde_json::json;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// 首页返回 `rows` 行与 cursor `c1`；带 cursor 的翻页回 500；`_sql/close` 记下正文，等 `stall` 后回 `close` 状态。
#[derive(Clone)]
struct Stub {
    rows: usize,
    close: StatusCode,
    stall: Duration,
    closed: Arc<Mutex<Vec<String>>>,
}

async fn reply(State(stub): State<Stub>, uri: Uri, body: String) -> Response {
    if uri.path() == "/_sql/close" {
        stub.closed.lock().unwrap().push(body);
        tokio::time::sleep(stub.stall).await;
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

async fn engine(rows: usize, close: StatusCode, stall: Duration) -> (ElasticsearchEngine, Stub) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let stub = Stub {
        rows,
        close,
        stall,
        closed: Arc::default(),
    };
    let app = Router::new().fallback(reply).with_state(stub.clone());
    tokio::spawn(async move { crate::serve_router(listener, app).await });
    let engine = ElasticsearchEngine::new(&url, ElasticsearchOptions::new()).unwrap();
    (engine, stub)
}

#[tokio::test]
async fn a_failed_page_still_closes_the_open_cursor() {
    let (engine, stub) = engine(1, StatusCode::OK, Duration::ZERO).await;
    let query = RawQuery::new("SELECT n FROM docs").limit(10);
    assert_eq!(engine.raw(&query).await, Err(SearchError::Unavailable));
    let deadline = Instant::now() + crate::support::EVENT_LIMIT;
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
    let (engine, stub) = engine(3, StatusCode::INTERNAL_SERVER_ERROR, Duration::ZERO).await;
    let query = RawQuery::new("SELECT n FROM docs").limit(2);
    let rows = engine.raw(&query).await.unwrap();
    assert_eq!(rows.rows, [vec![json!(0)], vec![json!(1)]]);
    assert!(rows.truncated);
    assert_eq!(stub.closed.lock().unwrap().len(), 1);
}

/// 每页都没有行；`advance` 时每次翻页回一个新 cursor，否则一直回首页的 `c0`。带 cursor 的翻页请求计入 `pages`。
#[derive(Clone)]
struct EmptyPages {
    advance: bool,
    pages: Arc<AtomicUsize>,
}

async fn empty_page(State(stub): State<EmptyPages>, uri: Uri, body: String) -> Response {
    if uri.path() == "/_sql/close" {
        return (StatusCode::OK, "{}").into_response();
    }
    let cursor = if body.contains("\"cursor\"") {
        let page = stub.pages.fetch_add(1, Ordering::SeqCst) + 1;
        if stub.advance {
            format!("c{page}")
        } else {
            "c0".to_owned()
        }
    } else {
        "c0".to_owned()
    };
    let page = json!({"columns": [{"name": "n"}], "rows": [], "cursor": cursor});
    (
        StatusCode::OK,
        [("content-type", "application/json")],
        page.to_string(),
    )
        .into_response()
}

async fn empty_engine(advance: bool) -> (ElasticsearchEngine, Arc<AtomicUsize>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let stub = EmptyPages {
        advance,
        pages: Arc::default(),
    };
    let pages = stub.pages.clone();
    let app = Router::new().fallback(empty_page).with_state(stub);
    tokio::spawn(async move { crate::serve_router(listener, app).await });
    let engine = ElasticsearchEngine::new(&url, ElasticsearchOptions::new()).unwrap();
    (engine, pages)
}

/// 返回空页且游标未推进时立即按引擎错误终止翻页。
#[tokio::test]
async fn an_empty_page_that_keeps_the_cursor_is_an_engine_error() {
    let (engine, pages) = empty_engine(false).await;
    let query = RawQuery::new("SELECT n FROM docs").limit(10);
    let result = tokio::time::timeout(crate::support::EVENT_LIMIT, engine.raw(&query)).await;
    assert!(
        matches!(result, Ok(Err(SearchError::Engine(_)))),
        "{result:?}"
    );
    assert_eq!(pages.load(Ordering::SeqCst), 1);
}

/// 取够 2501 行至多 4 页（含首页）；cursor 一直推进却没有行时停在页数上限，按引擎错误返回。
#[tokio::test]
async fn paging_stops_at_the_page_limit() {
    let (engine, pages) = empty_engine(true).await;
    let query = RawQuery::new("SELECT n FROM docs").limit(2_500);
    let result = tokio::time::timeout(crate::support::EVENT_LIMIT, engine.raw(&query)).await;
    assert!(
        matches!(result, Ok(Err(SearchError::Engine(_)))),
        "{result:?}"
    );
    assert_eq!(pages.load(Ordering::SeqCst), 3);
}

#[tokio::test]
async fn a_caller_cancelled_during_the_close_request_still_closes_the_cursor() {
    let (engine, stub) = engine(3, StatusCode::OK, Duration::from_secs(1)).await;
    let query = RawQuery::new("SELECT n FROM docs").limit(2);
    let cancelled = tokio::time::timeout(Duration::from_millis(200), engine.raw(&query)).await;
    assert!(
        cancelled.is_err(),
        "the close request must still be in flight"
    );
    let deadline = Instant::now() + crate::support::EVENT_LIMIT;
    while stub.closed.lock().unwrap().len() < 2 {
        assert!(
            Instant::now() < deadline,
            "dropping mid-close did not resend it"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}
