use kxed_core::http::extract::State;
use kxed_core::http::{HeaderMap, Method, Router, StatusCode, Uri};
use kxed_plugins::analytics::LakeEngine;
use kxed_plugins::search::IndexSchema;
use serde_json::Value;
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub const SEARCH_FIRST: &str = include_str!("../fixtures/lake/search_first.json");
pub const SEARCH_PAGE1: &str = include_str!("../fixtures/lake/search_page1.json");
pub const FINAL: &str = include_str!("../fixtures/lake/final.json");
pub const COUNT: &str = include_str!("../fixtures/lake/count.json");
pub const ANALYTICS: &str = include_str!("../fixtures/lake/analytics.json");
pub const RAW: &str = include_str!("../fixtures/lake/raw.json");
pub const FAILED: &str = include_str!("../fixtures/lake/failed.json");
pub const RUNNING: &str = include_str!("../fixtures/lake/running.json");
pub const SQL_INVERTED: &str = include_str!("../fixtures/lake/search_inverted.sql");
pub const SQL_SUBSTRING: &str = include_str!("../fixtures/lake/search_substring.sql");
pub const SQL_ANALYTICS: &str = include_str!("../fixtures/lake/analytics.sql");

#[derive(Default)]
pub struct Stub {
    pub posts: Mutex<VecDeque<(u16, String)>>,
    pub gets: Mutex<HashMap<String, (u16, String)>>,
    pub seen: Mutex<Vec<(Method, String, HeaderMap, Value)>>,
    pub delay: Duration,
}

impl Stub {
    pub fn post(&self, status: u16, body: &str) {
        self.posts
            .lock()
            .unwrap()
            .push_back((status, body.to_owned()));
    }

    pub fn get(&self, path: &str, body: &str) {
        let reply = (200, body.to_owned());
        self.gets.lock().unwrap().insert(path.to_owned(), reply);
    }

    pub fn paths(&self) -> String {
        let seen = self.seen.lock().unwrap();
        seen.iter()
            .map(|seen| seen.1.as_str())
            .collect::<Vec<_>>()
            .join(" ")
    }

    pub fn body(&self, index: usize) -> Value {
        self.seen.lock().unwrap()[index].3.clone()
    }

    /// 每条提交的 SQL 占一行，与 `fixtures/lake/*.sql` 快照逐字比较。
    pub fn statements(&self) -> String {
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

pub async fn serve(stub: &Arc<Stub>) -> LakeEngine {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let app = Router::new().fallback(handle).with_state(stub.clone());
    tokio::spawn(async move { crate::serve_router(listener, app).await });
    let dsn = format!("lake://reader:p%40ss@{address}/sales?warehouse=wh&sslmode=disable");
    LakeEngine::new(&dsn).unwrap()
}

pub fn schema() -> IndexSchema {
    IndexSchema::new("orders", "orders", "id")
        .searchable(["title", "body"])
        .filterable(["tenant_id", "status", "views"])
        .sortable(["views"])
        .aggregatable(["status", "views", "published_at"])
}
