//! `SearchPlugin` 启动建索引的两条失败路径：引擎不可达时照常启动并在首次写入前补建（并发首次写入只补建一次），mapping 冲突时启动失败。
//! 用本地 Elasticsearch stub 回包，不需要真实集群。

use crate::sync::support::{Item, item};
use kxed_core::http::extract::State;
use kxed_core::http::response::{IntoResponse, Response};
use kxed_core::http::{Method, Router, StatusCode, Uri};
use kxed_core::testing::PluginHarness;
use kxed_plugins::seaorm::SeaOrmPlugin;
use kxed_plugins::search::sync::SyncRegistry;
use kxed_plugins::search::{OperationOutcome, Search, SearchError, SearchPlugin};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use tempfile::TempDir;

const CREATE: &str = "PUT /sync_items";
const BULK: &str = "POST /sync_items/_bulk";

/// `down` 时每个请求回 503；索引由 `PUT /sync_items` 建出，`conflict` 时追加 mapping 回 400。
#[derive(Default)]
struct Cluster {
    down: AtomicBool,
    conflict: bool,
    created: AtomicBool,
    creates: AtomicUsize,
    requests: Mutex<Vec<String>>,
}

impl Cluster {
    fn position(&self, request: &str) -> Option<usize> {
        let requests = self.requests.lock().unwrap();
        requests.iter().position(|seen| seen == request)
    }
}

async fn reply(State(cluster): State<Arc<Cluster>>, method: Method, uri: Uri) -> Response {
    let path = uri.path();
    let request = format!("{method} {path}");
    cluster.requests.lock().unwrap().push(request.clone());
    let (status, body) = if cluster.down.load(Ordering::SeqCst) {
        (StatusCode::SERVICE_UNAVAILABLE, "")
    } else if path.ends_with("/_bulk") {
        (
            StatusCode::OK,
            r#"{"errors":false,"items":[{"index":{"status":201}}]}"#,
        )
    } else if path.ends_with("/_mapping") && cluster.conflict {
        (
            StatusCode::BAD_REQUEST,
            r#"{"error":{"type":"illegal_argument_exception"}}"#,
        )
    } else if method == Method::HEAD {
        if cluster.created.load(Ordering::SeqCst) {
            (StatusCode::OK, "")
        } else {
            (StatusCode::NOT_FOUND, "")
        }
    } else {
        if request == CREATE {
            cluster.created.store(true, Ordering::SeqCst);
            cluster.creates.fetch_add(1, Ordering::SeqCst);
        }
        (StatusCode::OK, r#"{"acknowledged":true}"#)
    };
    (status, [("content-type", "application/json")], body).into_response()
}

async fn stub(cluster: Cluster) -> (String, Arc<Cluster>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let cluster = Arc::new(cluster);
    let app = Router::new().fallback(reply).with_state(cluster.clone());
    tokio::spawn(async move { crate::serve_router(listener, app).await });
    (url, cluster)
}

fn harness(url: &str, dir: &TempDir) -> PluginHarness {
    let database = format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("startup.db").display()
    );
    PluginHarness::new()
        .config_override("database.url", database.as_str())
        .config_override("search.engine", "elasticsearch")
        .config_override("search.elasticsearch.url", url)
        .plugin(SeaOrmPlugin::new())
        .plugin(SearchPlugin::new().with_sync(SyncRegistry::new().register::<Item>()))
}

/// 同步关闭（默认）时没有 relay 补建：启动照常完成，`Search` 在首次写入前建索引，补建前不发 bulk。
#[tokio::test]
async fn an_engine_unreachable_at_startup_gets_the_index_before_the_first_write() {
    let (url, cluster) = stub(Cluster::default()).await;
    cluster.down.store(true, Ordering::SeqCst);
    let dir = tempfile::tempdir().unwrap();
    let mut running = harness(&url, &dir).boot().await.unwrap();
    assert!(running.readiness().is_ready());
    assert_eq!(cluster.creates.load(Ordering::SeqCst), 0);

    let search = running.require_state::<Search>().unwrap();
    let model = item::Model {
        id: 1,
        title: "first".to_owned(),
        hidden: false,
    };
    assert_eq!(
        search.sync::<Item>(&model, 1).await,
        Err(SearchError::Unavailable)
    );
    assert_eq!(cluster.position(BULK), None);

    cluster.down.store(false, Ordering::SeqCst);
    assert_eq!(
        search.sync::<Item>(&model, 2).await,
        Ok(OperationOutcome::Applied)
    );
    assert_eq!(
        search.sync::<Item>(&model, 3).await,
        Ok(OperationOutcome::Applied)
    );
    assert_eq!(cluster.creates.load(Ordering::SeqCst), 1);
    let created = cluster.position(CREATE).expect("the index is created");
    let written = cluster.position(BULK).expect("the document is written");
    assert!(created < written, "{:?}", cluster.requests.lock().unwrap());
    running.shutdown().await.unwrap();
}

/// 引擎恢复后的一批并发首次写入只补建一次：`HEAD /sync_items` 只发一次，其余调用等它的结局。
#[tokio::test]
async fn concurrent_first_writes_share_one_index_creation() {
    let (url, cluster) = stub(Cluster::default()).await;
    cluster.down.store(true, Ordering::SeqCst);
    let dir = tempfile::tempdir().unwrap();
    let mut running = harness(&url, &dir).boot().await.unwrap();
    let search = running.require_state::<Search>().unwrap();
    let recovered = cluster.requests.lock().unwrap().len();
    cluster.down.store(false, Ordering::SeqCst);

    let writes = (1..=16).map(|version| {
        let search = search.clone();
        tokio::spawn(async move {
            let model = item::Model {
                id: version as i64,
                title: "concurrent".to_owned(),
                hidden: false,
            };
            search.sync::<Item>(&model, version).await
        })
    });
    for write in futures_util::future::join_all(writes).await {
        assert_eq!(write.unwrap(), Ok(OperationOutcome::Applied));
    }
    let probes = cluster.requests.lock().unwrap()[recovered..]
        .iter()
        .filter(|request| request.as_str() == "HEAD /sync_items")
        .count();
    assert_eq!(probes, 1);
    assert_eq!(cluster.creates.load(Ordering::SeqCst), 1);
    running.shutdown().await.unwrap();
}

/// 已有索引的 mapping 与 schema 冲突时启动失败，不带着与 schema 不符的索引运行。
#[tokio::test]
async fn a_mapping_conflict_at_startup_fails_the_boot() {
    let (url, _cluster) = stub(Cluster {
        conflict: true,
        created: AtomicBool::new(true),
        ..Cluster::default()
    })
    .await;
    let dir = tempfile::tempdir().unwrap();
    match harness(&url, &dir).boot().await {
        Ok(mut running) => {
            running.shutdown().await.unwrap();
            panic!("boot must fail on a mapping conflict");
        }
        Err(error) => {
            let message = error.to_string();
            assert!(
                message.contains("search index sync_items setup failed"),
                "{message}"
            );
            assert!(message.contains("conflicts with the schema"), "{message}");
        }
    }
}
