//! 当前 `axum 0.8.9` 的 Golden HTTP 行为快照测试：锁定状态码、关键响应头与响应体形状，作为替换自有 HTTP 层时的不可变回归契约。

#[cfg(any(feature = "security", feature = "compression"))]
mod middleware_compat;
mod protocol_gaps;
mod routing_and_extract;
mod transport_boundaries;

use kxed::app::Running;
use kxed::config::ConfigLoader;
use kxed::http::TrailingSlashPolicy;
use kxed::http::extract::Form;
use kxed::prelude::*;
use kxed::serde_json::{Value, json};
use kxed_core::testing::EVENT_LIMIT;
use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::Notify;

#[derive(Debug, Deserialize, Serialize)]
pub(crate) struct EchoPayload {
    pub(crate) name: String,
    pub(crate) count: u32,
}

#[derive(Debug, Deserialize, Serialize)]
pub(crate) struct SearchParams {
    pub(crate) page: u32,
    pub(crate) tag: String,
}

#[derive(Clone)]
pub(crate) struct CancelTracker {
    pub(crate) entered: Arc<Notify>,
    pub(crate) dropped: Arc<AtomicBool>,
    pub(crate) dropped_notify: Arc<Notify>,
}

impl CancelTracker {
    pub(crate) fn new() -> Self {
        Self {
            entered: Arc::new(Notify::new()),
            dropped: Arc::new(AtomicBool::new(false)),
            dropped_notify: Arc::new(Notify::new()),
        }
    }
}

struct DropSignal {
    dropped: Arc<AtomicBool>,
    notify: Arc<Notify>,
}

impl Drop for DropSignal {
    fn drop(&mut self) {
        self.dropped.store(true, Ordering::Release);
        self.notify.notify_one();
    }
}

pub(crate) fn snapshot_config(overrides: &[(&str, Value)]) -> ConfigLoader {
    let mut loader = ConfigLoader::testing();
    let base = [
        ("fabric.cluster.bind", json!("127.0.0.1:0")),
        ("fabric.gossip.bind", json!("127.0.0.1:0")),
        ("server.http.bind", json!("127.0.0.1:0")),
        ("tasks.storage.url", json!("sqlite::memory:")),
    ];
    for (key, value) in base.iter().chain(overrides) {
        loader = loader.with_override(key, value).expect("config override");
    }
    loader
}

pub(crate) async fn start_snapshot_app(
    trailing_slash: TrailingSlashPolicy,
    overrides: &[(&str, Value)],
    tracker: Option<CancelTracker>,
) -> Running {
    App::new()
        .config(snapshot_config(overrides))
        .routes(move |router| {
            router.trailing_slash(trailing_slash);
            router
                .post("/api/json", |Json(body): Json<EchoPayload>| async move {
                    Json(body)
                })
                .get(
                    "/api/query",
                    |Query(params): Query<SearchParams>| async move { Json(params) },
                )
                .post("/api/form", |Form(params): Form<SearchParams>| async move {
                    Json(params)
                })
                .get("/api/items/{id}", |Path(id): Path<u32>| async move {
                    id.to_string()
                })
                .get(
                    "/api/text/{value}",
                    |Path(value): Path<String>| async move { value },
                )
                .get(
                    "/api/bot{token}/send",
                    |Path(token): Path<String>| async move { token },
                )
                .post(
                    "/api/raw",
                    |body: Bytes| async move { body.len().to_string() },
                )
                .get("/api/ping", || async { "pong" })
                .get("/api/panic", || async {
                    panic!("snapshot boom");
                    #[allow(unreachable_code)]
                    "unreachable"
                })
                .route("/api/opt", kxed::http::options(|| async { "options-ok" }));
            if let Some(tracker) = tracker {
                router.get("/api/slow-drop", move || {
                    let tracker = tracker.clone();
                    async move {
                        let _guard = DropSignal {
                            dropped: tracker.dropped.clone(),
                            notify: tracker.dropped_notify.clone(),
                        };
                        tracker.entered.notify_one();
                        std::future::pending::<()>().await;
                        "done"
                    }
                });
            }
        })
        .start()
        .await
        .expect("start snapshot app")
}

pub(crate) fn no_redirect_client() -> reqwest::Client {
    reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .expect("reqwest client")
}

pub(crate) struct RawResponse {
    pub(crate) status: u16,
    pub(crate) headers: BTreeMap<String, String>,
    pub(crate) body: String,
}

pub(crate) async fn raw_exchange(addr: SocketAddr, request: &[u8]) -> RawResponse {
    let mut stream = TcpStream::connect(addr).await.expect("connect");
    let _ = stream.write_all(request).await;
    let mut bytes = Vec::new();
    let _ = tokio::time::timeout(EVENT_LIMIT, stream.read_to_end(&mut bytes))
        .await
        .expect("raw HTTP response in time");
    parse_raw_response(&bytes)
}

pub(crate) fn parse_raw_response(bytes: &[u8]) -> RawResponse {
    let text = String::from_utf8_lossy(bytes);
    let (head, body) = text
        .split_once("\r\n\r\n")
        .unwrap_or_else(|| panic!("invalid raw HTTP response: {text:?}"));
    let mut lines = head.lines();
    let status_line = lines.next().expect("status line");
    let status = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|code| code.parse().ok())
        .unwrap_or_else(|| panic!("invalid status line: {status_line:?}"));
    let mut headers = BTreeMap::new();
    for line in lines {
        if let Some((name, value)) = line.split_once(':') {
            headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_owned());
        }
    }
    RawResponse {
        status,
        headers,
        body: body.to_owned(),
    }
}

pub(crate) async fn assert_json_error(response: reqwest::Response, status: u16, code: &str) {
    assert_eq!(response.status().as_u16(), status);
    let content_type = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .to_owned();
    assert!(
        content_type.starts_with("application/json"),
        "expected json content-type, got {content_type:?}"
    );
    let body: Value = response.json().await.expect("json error body");
    assert_eq!(body["error"], code, "{body}");
    assert_eq!(body["status"], status, "{body}");
    assert!(body["message"].is_string(), "{body}");
}
