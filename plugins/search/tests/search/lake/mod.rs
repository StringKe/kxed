//! LakeEngine 的协议合同：本地 HTTP stub 回放 `tests/search/fixtures/lake` 中按官方协议构造的响应，
//! 断言提交的 SQL、会话与请求头、翻页与释放、类型解码和错误映射。真实服务用例需要 `KXED_TEST_SEARCH_LAKE_URL`。

mod hydrate;
mod stub;

use kxed_plugin_search::{
    AnalyticsEngine, AnalyticsQuery, ColumnRole, Comparison, Dimension, Engine, Filter,
    FilterValue, Interval, LakeEngine, LakeTable, Metric, RawQuery, Scope, SearchEngine,
    SearchError, SearchRequest, SortOrder, TextMatch, Total,
};
use serde_json::{json, Value};
use std::ops::Bound;
use std::sync::Arc;
use std::time::Duration;
use stub::*;

#[tokio::test]
async fn search_follows_pages_counts_and_releases() {
    let stub = Arc::new(Stub::default());
    stub.post(200, SEARCH_FIRST);
    stub.post(200, COUNT);
    stub.get("/v1/query/q-search/page/1", SEARCH_PAGE1);
    stub.get("/v1/query/q-search/final", FINAL);
    stub.get("/v1/query/q-count/final", FINAL);
    let table = LakeTable::in_database("analytics", "orders_v2");
    let lake = serve(&stub).await.with_table("orders", table);
    assert!(lake.caps().relevance && lake.caps().raw_sql);
    let request = SearchRequest::new(Scope::tenant("tenant_id", 7))
        .text("Rust O'Brien")
        .filter(Filter::any_of("status", ["paid", "sent"]))
        .sort("views", SortOrder::Desc)
        .page(0, 2);
    let hits = lake.search(&schema(), &request).await.unwrap();
    assert_eq!(hits.keys, ["3", "1"]);
    assert_eq!(hits.total, Total::Exact(7));
    assert_eq!(stub.statements(), SQL_INVERTED);
    let paths = "/v1/query /v1/query/q-search/page/1 /v1/query/q-search/final \
                 /v1/query /v1/query/q-count/final";
    assert_eq!(stub.paths(), paths);
    let body = stub.body(0);
    assert_eq!(body["session"]["database"], "sales");
    assert_eq!(body["session"]["settings"]["timezone"], "UTC");
    assert_eq!(body["session"]["settings"]["sql_dialect"], "PostgreSQL");
    assert_eq!(
        body["session"]["settings"]["max_execute_time_in_seconds"],
        "30"
    );
    let seen = stub.seen.lock().unwrap();
    for (_, _, headers, _) in seen.iter() {
        assert_eq!(headers["authorization"], "Basic cmVhZGVyOnBAc3M=");
        assert_eq!(headers["x-databend-warehouse"], "wh");
    }
    assert_eq!(seen[1].2["x-databend-sticky-node"], "node-a");
}

#[tokio::test]
async fn substring_mode_has_no_relevance() {
    let stub = Arc::new(Stub::default());
    stub.post(200, SEARCH_PAGE1);
    stub.get("/v1/query/q-search/final", FINAL);
    let lake = serve(&stub).await.with_text_match(TextMatch::Substring);
    assert!(!lake.caps().relevance && !lake.caps().full_text);
    let request = SearchRequest::new(Scope::global()).text("Rust");
    let hits = lake.search(&schema(), &request).await.unwrap();
    assert_eq!(
        (hits.keys, hits.total),
        (vec!["1".to_owned()], Total::Exact(1))
    );
    assert_eq!(stub.statements(), SQL_SUBSTRING);
}

#[tokio::test]
async fn analytics_compiles_and_decodes_rows() {
    let stub = Arc::new(Stub::default());
    stub.post(200, ANALYTICS);
    stub.get("/v1/query/q-analytics/final", FINAL);
    let lake = serve(&stub).await;
    let (low, high) = (FilterValue::Int(10), FilterValue::Int(100));
    let range = Filter::range("views", Bound::Included(low), Bound::Excluded(high));
    let query = AnalyticsQuery::new(schema(), Scope::tenant("tenant_id", 7))
        .filter(range)
        .group_by(Dimension::field("status"))
        .group_by(Dimension::time("published_at", Interval::Day))
        .metric(Metric::Count)
        .metric(Metric::Avg("views".to_owned()))
        .having(Metric::Count, Comparison::Gte, 1.0)
        .order_by("count", SortOrder::Desc)
        .limit(2);
    let rows = lake.analyze(&query).await.unwrap();
    assert_eq!(stub.statements(), SQL_ANALYTICS);
    assert!(rows.truncated);
    let draft = vec![
        json!("draft"),
        json!("2026-09-28T00:00:00Z"),
        json!(1),
        json!(20.0),
    ];
    let published = vec![
        json!("published"),
        json!("2026-09-27T00:00:00Z"),
        json!(2),
        Value::Null,
    ];
    assert_eq!(rows.rows, [draft, published]);
    assert_eq!(rows.value(1, "count"), Some(&json!(2)));
}

#[tokio::test]
async fn raw_binds_literals_and_stays_read_only() {
    let stub = Arc::new(Stub::default());
    stub.post(200, RAW);
    stub.get("/v1/query/q-raw/final", FINAL);
    let lake = serve(&stub).await;
    let denied = lake.raw(&RawQuery::new("DELETE FROM orders")).await;
    assert!(matches!(denied, Err(SearchError::InvalidRequest(_))));
    assert!(stub.paths().is_empty());
    let query = RawQuery::new("SELECT id, name, ok FROM orders WHERE name = ? AND id > ?;")
        .bind("O'Re\\illy")
        .bind(0)
        .limit(1);
    let rows = lake.raw(&query).await.unwrap();
    let bound = "SELECT id, name, ok FROM orders WHERE name = 'O''Re\\\\illy' AND id > 0\n";
    assert_eq!(stub.statements(), bound);
    let names: Vec<_> = rows
        .columns
        .iter()
        .map(|column| column.name.as_str())
        .collect();
    assert_eq!(names, ["id", "name", "ok"]);
    assert!(rows
        .columns
        .iter()
        .all(|column| column.role == ColumnRole::Raw));
    assert_eq!(
        rows.rows,
        [vec![json!(1), json!("O'Re\\illy"), json!(true)]]
    );
    assert!(rows.truncated);
}

#[tokio::test]
async fn errors_map_to_stable_categories() {
    let stub = Arc::new(Stub::default());
    stub.post(200, FAILED);
    let rejected = r#"{"error":{"code":5100,"message":"secret_token rejected"}}"#;
    stub.post(400, rejected);
    stub.post(401, rejected);
    stub.post(503, "");
    stub.get("/v1/query/q-bad/final", FINAL);
    let lake = serve(&stub).await;
    let request = SearchRequest::new(Scope::global());
    for expected in ["1005", "400 with error code 5100"] {
        let result = lake.search(&schema(), &request).await;
        let Err(SearchError::Engine(message)) = result else {
            panic!("expected an engine error, got {result:?}");
        };
        assert!(
            message.contains(expected) && !message.contains("secret_token"),
            "{message}"
        );
    }
    // 凭据被拒与 5xx 一样可退避恢复，不能按引擎错误消耗 sync 的重试次数。
    for _ in 0..2 {
        assert_eq!(
            lake.search(&schema(), &request).await,
            Err(SearchError::Unavailable)
        );
    }
    assert!(stub.paths().contains("/v1/query/q-bad/final"));
    let closed = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = closed.local_addr().unwrap();
    drop(closed);
    let offline = LakeEngine::new(&format!("lake://{address}/sales?sslmode=disable")).unwrap();
    assert_eq!(
        offline.search(&schema(), &request).await,
        Err(SearchError::Unavailable)
    );
}

#[tokio::test]
async fn foreign_page_uris_and_row_caps_stop_the_query() {
    let stub = Arc::new(Stub::default());
    let mut foreign: Value = serde_json::from_str(SEARCH_FIRST).unwrap();
    foreign["next_uri"] = json!("https://evil.example/v1/query/q-search/page/1");
    stub.post(200, &foreign.to_string());
    stub.post(200, SEARCH_FIRST);
    stub.post(200, COUNT);
    stub.get("/v1/query/q-search/kill", "");
    stub.get("/v1/query/q-count/final", FINAL);
    let lake = serve(&stub).await;
    let request = SearchRequest::new(Scope::global()).text("rust");
    let rejected = lake.search(&schema(), &request.clone().page(0, 5)).await;
    assert!(matches!(rejected, Err(SearchError::Engine(message)) if message.contains("page URI")));
    let hits = lake.search(&schema(), &request.page(0, 1)).await.unwrap();
    assert_eq!(
        (hits.keys, hits.total),
        (vec!["3".to_owned()], Total::Exact(7))
    );
    let paths = "/v1/query /v1/query/q-search/kill /v1/query /v1/query/q-search/kill \
                 /v1/query /v1/query/q-count/final";
    assert_eq!(stub.paths(), paths);
}

#[tokio::test]
async fn deadline_kills_a_running_query() {
    let stub = Arc::new(Stub {
        delay: Duration::from_millis(100),
        ..Stub::default()
    });
    stub.post(200, RUNNING);
    stub.get("/v1/query/q-slow/page/1", RUNNING);
    let lake = serve(&stub)
        .await
        .with_query_timeout(Duration::from_secs(1));
    let request = SearchRequest::new(Scope::global());
    assert_eq!(
        lake.search(&schema(), &request).await,
        Err(SearchError::Unavailable)
    );
    assert!(stub.paths().ends_with("/v1/query/q-slow/kill"));
    assert_eq!(
        stub.body(0)["session"]["settings"]["max_execute_time_in_seconds"],
        "1"
    );
}

#[tokio::test]
async fn dropped_caller_kills_the_submitted_query() {
    let stub = Arc::new(Stub {
        delay: Duration::from_millis(200),
        ..Stub::default()
    });
    stub.post(200, RUNNING);
    stub.get("/v1/query/q-slow/page/1", RUNNING);
    let lake = serve(&stub).await;
    let request = SearchRequest::new(Scope::global());
    let schema = schema();
    let caller = lake.search(&schema, &request);
    let dropped = tokio::time::timeout(Duration::from_millis(300), caller).await;
    assert!(dropped.is_err());
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while !stub.paths().ends_with("/v1/query/q-slow/kill") {
        assert!(tokio::time::Instant::now() < deadline, "{}", stub.paths());
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// 真实 TiDB Cloud Lake：连接串形如 `lake://user:password@host:443/database?warehouse=name`。
#[tokio::test]
#[ignore = "requires KXED_TEST_SEARCH_LAKE_URL pointing to a TiDB Cloud Lake warehouse"]
async fn real_lake_round_trips_literals() {
    let dsn = std::env::var("KXED_TEST_SEARCH_LAKE_URL").expect("set KXED_TEST_SEARCH_LAKE_URL");
    let lake = LakeEngine::new(&dsn).unwrap();
    let text = "x'y\\z \u{2603} 全文";
    let query = RawQuery::new("SELECT 1 AS one, ? AS s, NULL AS n").bind(text);
    let rows = lake.raw(&query).await.unwrap();
    assert_eq!(rows.value(0, "one"), Some(&json!(1)));
    assert_eq!(rows.value(0, "s"), Some(&json!(text)));
    assert_eq!(rows.value(0, "n"), Some(&Value::Null));
}
