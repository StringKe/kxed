//! `session_block` 的串行、等待与租约到期，以及不支持租约的 backend 按 App 路由图判定启动失败。

use http_body_util::BodyExt;
use kxed_core::http::Body;
use kxed_core::http::Request;
use kxed_core::http::Response;
use kxed_core::http::Router;
use kxed_core::http::get;
use kxed_core::http::header::{COOKIE, RETRY_AFTER, SET_COOKIE};
use kxed_core::http::{HeaderMap, StatusCode};
use kxed_core::testing::{EVENT_LIMIT, PluginHarness, RunningPluginHarness};
use kxed_plugins::session::tower_sessions_core::session_store;
use kxed_plugins::session::{
    LoadedRecord, MemorySessionStore, Session, SessionBackend, SessionKey, SessionPlugin,
    StoredRecord, session_block,
};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{Notify, mpsc};

const LEASE: Duration = Duration::from_secs(600);

/// 持有请求在 `release` 里各有一个按 `x-tag` 取的闸门，进入 handler 时把 tag 发到 `entered`。
struct Gates {
    entered: mpsc::UnboundedSender<String>,
    release: HashMap<&'static str, Notify>,
}

fn tag(headers: &HeaderMap) -> String {
    headers["x-tag"].to_str().unwrap().to_owned()
}

async fn hold(gates: Arc<Gates>, session: Session, headers: HeaderMap) -> String {
    let value = session.get::<u64>("counter").await.unwrap().unwrap_or(0);
    session.insert("counter", value + 1).await.unwrap();
    let tag = tag(&headers);
    gates.entered.send(tag.clone()).unwrap();
    gates.release[tag.as_str()].notified().await;
    value.to_string()
}

async fn counter(session: Session) -> String {
    let value = session.get::<u64>("counter").await.unwrap().unwrap_or(0);
    session.insert("counter", value + 1).await.unwrap();
    value.to_string()
}

struct Fixture {
    running: RunningPluginHarness,
    entered: mpsc::UnboundedReceiver<String>,
    gates: Arc<Gates>,
}

async fn boot(tags: &[&'static str]) -> Fixture {
    let (sender, entered) = mpsc::unbounded_channel();
    let gates = Arc::new(Gates {
        entered: sender,
        release: tags.iter().map(|tag| (*tag, Notify::new())).collect(),
    });
    let holding = Arc::clone(&gates);
    let short = Arc::clone(&gates);
    let router = Router::new()
        .route(
            "/count",
            get(counter).layer(session_block(LEASE, EVENT_LIMIT)),
        )
        .route(
            "/quick",
            get(counter).layer(session_block(LEASE, Duration::from_millis(20))),
        )
        .route(
            "/nested",
            get(counter)
                .layer(session_block(LEASE, Duration::from_millis(20)))
                .layer(session_block(LEASE, EVENT_LIMIT)),
        )
        .route(
            "/hold",
            get(move |session: Session, headers: HeaderMap| {
                hold(Arc::clone(&holding), session, headers)
            })
            .layer(session_block(LEASE, EVENT_LIMIT)),
        )
        .route(
            "/short",
            get(move |session: Session, headers: HeaderMap| {
                hold(Arc::clone(&short), session, headers)
            })
            .layer(session_block(Duration::from_millis(1), EVENT_LIMIT)),
        );
    let running = PluginHarness::new()
        .plugin(SessionPlugin::new())
        .boot_http(router, None)
        .await
        .unwrap();
    Fixture {
        running,
        entered,
        gates,
    }
}

impl Fixture {
    async fn send(&self, path: &str, cookie: Option<&str>, tag: &str) -> Response {
        let mut request = Request::builder().uri(path).header("x-tag", tag);
        if let Some(cookie) = cookie {
            request = request.header(COOKIE, cookie);
        }
        self.running
            .http()
            .unwrap()
            .call_oneshot(request.body(Body::empty()).unwrap())
            .await
    }

    fn spawn(
        &self,
        path: &'static str,
        cookie: &str,
        tag: &'static str,
    ) -> tokio::task::JoinHandle<String> {
        let router = self.running.http().unwrap();
        let request = Request::builder()
            .uri(path)
            .header("x-tag", tag)
            .header(COOKIE, cookie)
            .body(Body::empty())
            .unwrap();
        tokio::spawn(async move { text(router.call_oneshot(request).await).await })
    }

    async fn cookie(&self) -> String {
        let response = self.send("/count", None, "-").await;
        let cookie = response.headers()[SET_COOKIE].to_str().unwrap();
        cookie.split(';').next().unwrap().to_owned()
    }

    async fn next_entered(&mut self) -> String {
        tokio::time::timeout(EVENT_LIMIT, self.entered.recv())
            .await
            .expect("a handler enters within EVENT_LIMIT")
            .unwrap()
    }

    fn release(&self, tag: &str) {
        self.gates.release[tag].notify_one();
    }
}

async fn text(response: Response) -> String {
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    String::from_utf8(bytes.to_vec()).unwrap()
}

/// 同一会话的并发请求按租约串行执行并观察前一请求落库结果，不同会话的并发请求互不阻塞。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn session_block_serializes_one_session_without_blocking_others() {
    let mut fixture = boot(&["first", "second", "other"]).await;
    let mine = fixture.cookie().await;
    let theirs = fixture.cookie().await;
    let first = fixture.spawn("/hold", &mine, "first");
    assert_eq!(fixture.next_entered().await, "first");
    let second = fixture.spawn("/hold", &mine, "second");
    let other = fixture.spawn("/hold", &theirs, "other");
    assert_eq!(fixture.next_entered().await, "other");
    fixture.release("other");
    assert_eq!(other.await.unwrap(), "1");
    fixture.release("first");
    assert_eq!(first.await.unwrap(), "1");
    assert_eq!(fixture.next_entered().await, "second");
    fixture.release("second");
    assert_eq!(
        second.await.unwrap(),
        "2",
        "the second request reads what the first one saved"
    );
    fixture.running.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn session_block_answers_429_when_the_wait_runs_out() {
    let mut fixture = boot(&["first"]).await;
    let mine = fixture.cookie().await;
    let first = fixture.spawn("/hold", &mine, "first");
    assert_eq!(fixture.next_entered().await, "first");
    let busy = fixture.send("/quick", Some(&mine), "busy").await;
    assert_eq!(busy.status(), StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(busy.headers()[RETRY_AFTER], "1");
    let body: serde_json::Value = serde_json::from_str(&text(busy).await).unwrap();
    assert_eq!(body["error"], "session_busy");
    fixture.release("first");
    assert_eq!(first.await.unwrap(), "1");
    let after = fixture.send("/quick", Some(&mine), "after").await;
    assert_eq!(after.status(), StatusCode::OK);
    assert_eq!(text(after).await, "2");
    fixture.running.shutdown().await.unwrap();
}

/// 持有者运行时间超过 `lease_duration` 后租约自动到期失效，同一会话的下一个请求直接获取新租约。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn session_block_lease_expires_while_the_holder_still_runs() {
    let mut fixture = boot(&["first", "second"]).await;
    let mine = fixture.cookie().await;
    let first = fixture.spawn("/short", &mine, "first");
    assert_eq!(fixture.next_entered().await, "first");
    let second = fixture.spawn("/short", &mine, "second");
    assert_eq!(fixture.next_entered().await, "second");
    fixture.release("first");
    fixture.release("second");
    first.await.unwrap();
    second.await.unwrap();
    fixture.running.shutdown().await.unwrap();
}

/// 只实现四个必需方法的自定义 backend：没有租约。
#[derive(Debug)]
struct WithoutLeases(MemorySessionStore);

impl SessionBackend for WithoutLeases {
    async fn create(&self, key: SessionKey, record: &StoredRecord) -> session_store::Result<bool> {
        self.0.create(key, record).await
    }

    async fn save(&self, key: SessionKey, record: &StoredRecord) -> session_store::Result<()> {
        self.0.save(key, record).await
    }

    async fn load(&self, key: SessionKey, max_bytes: usize) -> session_store::Result<LoadedRecord> {
        self.0.load(key, max_bytes).await
    }

    async fn delete(&self, key: SessionKey) -> session_store::Result<()> {
        self.0.delete(key).await
    }
}

#[tokio::test]
async fn session_block_fails_start_on_a_backend_without_leases() {
    let router = Router::new().route("/", get(counter).layer(session_block(LEASE, EVENT_LIMIT)));
    let error = PluginHarness::new()
        .plugin(SessionPlugin::backend(WithoutLeases(
            MemorySessionStore::new(16, 16),
        )))
        .boot_http(router, None)
        .await
        .err()
        .expect("a backend without leases must fail start")
        .to_string();
    assert!(
        error.contains("session_block needs a session backend with leases"),
        "{error}"
    );
    assert!(error.contains("WithoutLeases"), "{error}");
}

/// 判定只看本 App 的路由图：另一个 App 挂着 `session_block` 仍在运行，不影响没挂它的 App 用不支持租约的 backend 启动。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn another_apps_session_block_does_not_fail_a_backend_without_leases() {
    let mut blocking = boot(&[]).await;
    let mut plain = PluginHarness::new()
        .plugin(SessionPlugin::backend(WithoutLeases(
            MemorySessionStore::new(16, 16),
        )))
        .boot_http(Router::new().route("/", get(counter)), None)
        .await
        .expect("an App without session_block starts on a backend without leases");
    let response = plain
        .http()
        .unwrap()
        .call_oneshot(Request::builder().uri("/").body(Body::empty()).unwrap())
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    plain.shutdown().await.unwrap();
    blocking.running.shutdown().await.unwrap();
}

/// 定义时已物化的端点（`into_service`）启动期看不到，请求期仍不执行 handler，并点名 backend。
#[tokio::test]
async fn a_materialized_session_block_on_a_backend_without_leases_fails_the_request() {
    let materialized = Router::new()
        .route("/", get(counter).layer(session_block(LEASE, EVENT_LIMIT)))
        .into_service();
    let mut running = PluginHarness::new()
        .plugin(SessionPlugin::backend(WithoutLeases(
            MemorySessionStore::new(16, 16),
        )))
        .boot_http(
            Router::new().route(
                "/",
                get(move |req: Request| {
                    let materialized = materialized.clone();
                    async move { materialized.call(req).await }
                }),
            ),
            None,
        )
        .await
        .unwrap();
    let response = running
        .http()
        .unwrap()
        .call_oneshot(Request::builder().uri("/").body(Body::empty()).unwrap())
        .await;
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert!(response.headers().get(SET_COOKIE).is_none());
    running.shutdown().await.unwrap();
}

/// 组与路由各挂一层时内层认出外层已为本请求持有的租约，不与自己竞争到 429。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn nested_session_block_layers_reuse_the_held_lease() {
    let fixture = boot(&[]).await;
    let mine = fixture.cookie().await;
    let nested = fixture.send("/nested", Some(&mine), "nested").await;
    assert_eq!(nested.status(), StatusCode::OK);
    assert_eq!(text(nested).await, "1");
    let mut fixture = fixture;
    fixture.running.shutdown().await.unwrap();
}
