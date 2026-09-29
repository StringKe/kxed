//! LakeEngine 的协议合同：本地 HTTP stub 回放 `tests/fixtures/lake` 中按官方协议构造的响应，
//! 断言提交的 SQL、会话与请求头、翻页与释放、类型解码和错误映射。真实服务用例需要 `KXED_TEST_SEARCH_LAKE_URL`。
#![cfg(feature = "lake")]

use axum::extract::State;
use axum::http::{HeaderMap, Method, StatusCode, Uri};
use axum::Router;
use kxed_plugin_seaorm::sea_orm::{ConnectionTrait, Database, EntityTrait, Select};
use kxed_plugin_search::{
    AnalyticsEngine, AnalyticsQuery, ColumnRole, Comparison, Dimension, Engine, Filter,
    FilterValue, IndexSchema, Interval, LakeEngine, LakeTable, Metric, RawQuery, Scope, Search,
    SearchEngine, SearchError, SearchRequest, Searchable, SortOrder, TextMatch, Total,
};
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::ops::Bound;
use std::sync::{Arc, Mutex};
use std::time::Duration;

const SEARCH_FIRST: &str = include_str!("fixtures/lake/search_first.json");
const SEARCH_PAGE1: &str = include_str!("fixtures/lake/search_page1.json");
const FINAL: &str = include_str!("fixtures/lake/final.json");
const COUNT: &str = include_str!("fixtures/lake/count.json");
const ANALYTICS: &str = include_str!("fixtures/lake/analytics.json");
const RAW: &str = include_str!("fixtures/lake/raw.json");
const FAILED: &str = include_str!("fixtures/lake/failed.json");
const RUNNING: &str = include_str!("fixtures/lake/running.json");
const SQL_INVERTED: &str = include_str!("fixtures/lake/search_inverted.sql");
const SQL_SUBSTRING: &str = include_str!("fixtures/lake/search_substring.sql");
const SQL_ANALYTICS: &str = include_str!("fixtures/lake/analytics.sql");

#[derive(Default)]
struct Stub {
    posts: Mutex<VecDeque<(u16, String)>>,
    gets: Mutex<HashMap<String, (u16, String)>>,
    seen: Mutex<Vec<(Method, String, HeaderMap, Value)>>,
    delay: Duration,
}

impl Stub {
    fn post(&self, status: u16, body: &str) {
        self.posts
            .lock()
            .unwrap()
            .push_back((status, body.to_owned()));
    }

    fn get(&self, path: &str, body: &str) {
        let reply = (200, body.to_owned());
        self.gets.lock().unwrap().insert(path.to_owned(), reply);
    }

    fn paths(&self) -> String {
        let seen = self.seen.lock().unwrap();
        seen.iter()
            .map(|seen| seen.1.as_str())
            .collect::<Vec<_>>()
            .join(" ")
    }

    fn body(&self, index: usize) -> Value {
        self.seen.lock().unwrap()[index].3.clone()
    }

    /// 每条提交的 SQL 占一行，与 `fixtures/lake/*.sql` 快照逐字比较。
    fn statements(&self) -> String {
        let seen = self.seen.lock().unwrap();
        let posts = seen.iter().filter(|seen| seen.0 == Method::POST);
        posts
            .map(|seen| format!("{}\n", seen.3["sql"].as_str().unwrap()))
            .collect()
    }
}

async fn handle(
    State(stub): State<Arc<Stub>>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: String,
) -> (StatusCode, [(&'static str, &'static str); 1], String) {
    tokio::time::sleep(stub.delay).await;
    let path = uri.path().to_owned();
    let parsed = serde_json::from_str(&body).unwrap_or(Value::Null);
    let seen = (method.clone(), path.clone(), headers, parsed);
    stub.seen.lock().unwrap().push(seen);
    let reply = if method == Method::POST {
        stub.posts.lock().unwrap().pop_front()
    } else {
        stub.gets.lock().unwrap().get(&path).cloned()
    };
    let (status, body) = reply.unwrap_or((404, String::new()));
    let status = StatusCode::from_u16(status).unwrap();
    (status, [("content-type", "application/json")], body)
}

async fn serve(stub: &Arc<Stub>) -> LakeEngine {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let app = Router::new().fallback(handle).with_state(stub.clone());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let dsn = format!("lake://reader:p%40ss@{address}/sales?warehouse=wh&sslmode=disable");
    LakeEngine::new(&dsn).unwrap()
}

fn schema() -> IndexSchema {
    IndexSchema::new("orders", "orders", "id")
        .searchable(["title", "body"])
        .filterable(["tenant_id", "status", "views"])
        .sortable(["views"])
        .aggregatable(["status", "views", "published_at"])
}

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
    stub.post(
        401,
        r#"{"error":{"code":5100,"message":"secret_token rejected"}}"#,
    );
    stub.post(503, "");
    stub.get("/v1/query/q-bad/final", FINAL);
    let lake = serve(&stub).await;
    let request = SearchRequest::new(Scope::global());
    for expected in ["1005", "401 with error code 5100"] {
        let Err(SearchError::Engine(message)) = lake.search(&schema(), &request).await else {
            panic!("expected an engine error");
        };
        assert!(
            message.contains(expected) && !message.contains("secret_token"),
            "{message}"
        );
    }
    assert_eq!(
        lake.search(&schema(), &request).await,
        Err(SearchError::Unavailable)
    );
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

mod order {
    use kxed_plugin_seaorm::sea_orm::{self, entity::prelude::*};

    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "orders")]
    pub struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub id: i64,
        pub tenant_id: i64,
        pub title: String,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}
}

impl Searchable for order::Entity {
    const INDEX: &'static str = "orders";
    type Doc = Value;

    fn key(model: &order::Model) -> String {
        model.id.to_string()
    }

    fn document(_: &order::Model) -> Option<Value> {
        None
    }

    fn schema() -> IndexSchema {
        schema()
    }

    fn visible() -> Select<Self> {
        Self::find()
    }
}

/// 业务行在 TiDB（这里用 SQLite 代替），Lake 只给出有序 key；不在业务库或不在 scope 内的 key 计入 stale。
#[tokio::test]
async fn lake_keys_hydrate_from_the_business_database() {
    let stub = Arc::new(Stub::default());
    stub.post(200, SEARCH_FIRST);
    stub.get("/v1/query/q-search/page/1", SEARCH_PAGE1);
    stub.get("/v1/query/q-search/final", FINAL);
    let db = Arc::new(Database::connect("sqlite::memory:").await.unwrap());
    let ddl = "CREATE TABLE orders (id BIGINT PRIMARY KEY, tenant_id BIGINT NOT NULL, title TEXT NOT NULL)";
    db.execute_unprepared(ddl).await.unwrap();
    let rows = "INSERT INTO orders VALUES (1, 8, 'other tenant'), (3, 7, 'Rust order')";
    db.execute_unprepared(rows).await.unwrap();
    let search = Search::new(serve(&stub).await, db);
    let request = SearchRequest::new(Scope::tenant("tenant_id", 7)).text("rust");
    let page = search.search::<order::Entity>(request).await.unwrap();
    let ids: Vec<i64> = page.models.iter().map(|model| model.id).collect();
    assert_eq!((ids, page.stale), (vec![3], 1));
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
