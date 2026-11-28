#![cfg(all(feature = "testing", feature = "task-sqlite"))]
//! `fabric.discovery.mode = "storage"` 端到端多进程契约：不配置 `fabric.seeds`，两个独立进程仅凭同一份共享控制库即可在启动后自动发现对端并完成跨节点 Resident 路由；缺少共享存储时预检 fail-closed 拦截。

use kxed::app::AddrFile;
use kxed::prelude::*;
use std::process::{Child, Command, Stdio};
use std::time::Duration;

const CLUSTER_TAKEOVER_WINDOW: Duration = Duration::from_secs(15);
const DB_ENV: &str = "KXED_TEST_DISCOVERY_DB";
const CLUSTER_ENV: &str = "KXED_TEST_DISCOVERY_CLUSTER";
const ADDR_ENV: &str = "KXED_TEST_DISCOVERY_ADDR";

#[derive(Default)]
struct Counter {
    hits: u64,
}

#[derive(Deserialize, Serialize)]
struct Hit;

#[resident(name = "discovery.counter", idle = "5m")]
impl Resident for Counter {
    async fn activate(_ctx: &ResidentCtx) -> Result<Self, AppErr> {
        Ok(Self::default())
    }
}

#[handles]
impl Handles<Hit> for Counter {
    type Reply = u64;

    async fn handle(&mut self, _: Hit, _ctx: &ResidentCtx) -> Result<u64, AppErr> {
        self.hits += 1;
        Ok(self.hits)
    }
}

async fn hit_room(ctx: AppCtx, Path(room): Path<String>) -> Result<Json<u64>, AppErr> {
    let total = ctx.resident::<Counter>(room).call(Hit).await?;
    Ok(Json(total))
}

fn node_app(db_url: &str, cluster_id: &str, addr_file: Option<&str>) -> App {
    let mut loader = ConfigLoader::testing()
        .with_override("server.http.bind", "127.0.0.1:0")
        .unwrap()
        .with_override("tasks.storage.url", db_url)
        .unwrap()
        .with_override("fabric.cluster.id", cluster_id)
        .unwrap()
        .with_override("fabric.discovery.mode", "storage")
        .unwrap()
        .with_override("fabric.placement.expected_nodes", 2)
        .unwrap();
    if let Some(path) = addr_file {
        loader = loader.with_override("server.addr_file", path).unwrap();
    }
    App::new()
        .without_logging()
        .config(loader)
        .routes(|router| {
            router.route("/hit/{room}", post(hit_room));
        })
}

struct PeerGuard(Child);

impl Drop for PeerGuard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[kxed::tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "spawned by storage_discovery_forms_a_quorum_cluster_without_explicit_seeds"]
async fn node_entry() {
    let db_url = std::env::var(DB_ENV).expect("db url");
    let cluster_id = std::env::var(CLUSTER_ENV).expect("cluster id");
    let addr_file = std::env::var(ADDR_ENV).expect("addr file");
    node_app(&db_url, &cluster_id, Some(&addr_file))
        .run()
        .await
        .expect("peer node run");
}

#[kxed::tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn storage_discovery_forms_a_quorum_cluster_without_explicit_seeds() {
    let unshared = ConfigLoader::testing()
        .with_override("fabric.discovery.mode", "storage")
        .unwrap()
        .with_override("fabric.placement.expected_nodes", 2)
        .unwrap();
    let report = App::new().without_logging().config(unshared).check_config();
    assert!(!report.is_ok(), "{report}");
    assert!(
        report
            .errors
            .iter()
            .any(|err| err.contains("fabric.discovery.mode = \"storage\"")),
        "{:?}",
        report.errors
    );

    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("cluster-discovery.sqlite");
    let db_url = format!("sqlite://{}?mode=rwc", db_path.display());
    let addr_path = dir.path().join("peer.addr");
    let cluster_id = format!("kxed-storage-disc-{}", std::process::id());

    let node_a = node_app(&db_url, &cluster_id, None)
        .start()
        .await
        .expect("start node a");

    let peer_child = Command::new(std::env::current_exe().expect("test binary"))
        .args(["--exact", "node_entry", "--ignored", "--nocapture"])
        .env(DB_ENV, &db_url)
        .env(CLUSTER_ENV, &cluster_id)
        .env(ADDR_ENV, &addr_path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn peer node");
    let _peer = PeerGuard(peer_child);

    let peer_addrs = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        loop {
            if let Ok(addrs) = AddrFile::read(&addr_path) {
                return addrs;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("peer writes addr file");

    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let http_b = peer_addrs.http;
    let ready_a = format!("http://{}/readyz", node_a.http_addr());
    let ready_b = format!("http://{http_b}/readyz");
    let deadline = tokio::time::Instant::now() + CLUSTER_TAKEOVER_WINDOW;
    loop {
        let a_ok = client
            .get(&ready_a)
            .send()
            .await
            .is_ok_and(|res| res.status().is_success());
        let b_ok = client
            .get(&ready_b)
            .send()
            .await
            .is_ok_and(|res| res.status().is_success());
        if a_ok && b_ok {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "both nodes must discover each other via shared SQLite control rows and reach readyz 200"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }

    let first: u64 = client
        .post(format!("http://{}/hit/lobby", node_a.http_addr()))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let second: u64 = client
        .post(format!("http://{http_b}/hit/lobby"))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!((first, second), (1, 2));

    node_a.shutdown().await.expect("shutdown a");
}
