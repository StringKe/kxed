//! 真实进程共享同一个 Task 存储（缺省 SQLite，`backends` 换成真实库）：两个进程同时领取时每个订阅者只执行一次，
//! 执行中途被 SIGKILL 的投递在租期到期后由重启的进程完成，被 SIGSTOP 的见 `frozen`，`.within` 提交后 `every_process` 订阅者在两个进程各执行一次。
//! 子进程是本测试 binary 的 `node` 用例。

#[cfg(unix)]
mod frozen;

use super::after_commit::{create_shipments, use_database};
use super::task_state::{self, drained};
use super::{app_with, config_at, count, lines, park_ledger, sqlite_url, use_log, wait_for};
use super::{Storage, EVENT_LIMIT};
use kxed::app::AddrFile;
use std::collections::BTreeSet;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

const DB_ENV: &str = "KXED_TEST_EVENT_CHILD_DB";
const STORAGE_ENV: &str = "KXED_TEST_EVENT_CHILD_STORAGE_URL";
const NAMESPACE_ENV: &str = "KXED_TEST_EVENT_CHILD_NAMESPACE";
const LOG_ENV: &str = "KXED_TEST_EVENT_CHILD_LOG";
const ADDR_ENV: &str = "KXED_TEST_EVENT_CHILD_ADDR";
const PARK_ENV: &str = "KXED_TEST_EVENT_CHILD_PARK";
const SEEDS_ENV: &str = "KXED_TEST_EVENT_CHILD_SEEDS";
const STALL_ENV: &str = "KXED_TEST_EVENT_CHILD_STALL";
const NODE: &str = "durable_event::processes::node_entry";

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "child process entry of the durable_event process tests"]
async fn node_entry() {
    let env = |name| std::env::var_os(name).unwrap_or_else(|| panic!("{name:?} must be set"));
    use_log(PathBuf::from(env(LOG_ENV)));
    if env(PARK_ENV) == "1" {
        park_ledger();
    }
    #[cfg(unix)]
    if env(STALL_ENV) == "1" {
        frozen::stall();
    }
    let db = PathBuf::from(env(DB_ENV));
    use_database(&sqlite_url(&db), "shipments");
    let storage = Storage {
        url: env(STORAGE_ENV)
            .into_string()
            .expect("storage URL is UTF-8"),
        namespace: std::env::var(NAMESPACE_ENV).ok(),
    };
    let addr_file = PathBuf::from(env(ADDR_ENV));
    let mut loader = config_at(&storage, Some(&addr_file));
    if let Some(seed) = std::env::var_os(SEEDS_ENV) {
        let seed = seed.into_string().expect("seed address is UTF-8");
        loader = loader
            .with_override("fabric.seeds", vec![seed])
            .expect("seeds override")
            .with_override("fabric.placement.expected_nodes", 2)
            .expect("expected_nodes override");
    }
    let app = app_with(loader).routes(task_state::routes);
    #[cfg(unix)]
    let app = app.routes(frozen::routes);
    let running = app
        .start()
        .await
        .expect("node start");
    std::future::pending::<()>().await;
    drop(running);
}

struct Node {
    child: Child,
    http: SocketAddr,
    gossip: Option<SocketAddr>,
}

impl Drop for Node {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub(super) struct Shared {
    directory: tempfile::TempDir,
    log: PathBuf,
    storage: Storage,
}

impl Shared {
    fn new() -> Self {
        let directory = tempfile::tempdir().expect("tempdir");
        let storage = Storage::sqlite(&directory.path().join("tasks.sqlite"));
        Self::with(directory, storage)
    }

    /// 子进程共用 `storage`；SQLite 文件仍在临时目录里，只承载 `/ship` 的业务表。
    pub(super) fn on(storage: Storage) -> Self {
        Self::with(tempfile::tempdir().expect("tempdir"), storage)
    }

    fn with(directory: tempfile::TempDir, storage: Storage) -> Self {
        let log = directory.path().join("durable.log");
        Self {
            directory,
            log,
            storage,
        }
    }

    fn db(&self) -> PathBuf {
        self.directory.path().join("tasks.sqlite")
    }

    async fn spawn(&self, name: &str, park: bool, seed: Option<SocketAddr>) -> Node {
        self.launch(name, park, false, seed).await
    }

    /// `frozen` 的 `Stalled` 订阅者在这个进程里先停住一段再完成。
    #[cfg(unix)]
    async fn spawn_stalling(&self, name: &str) -> Node {
        self.launch(name, false, true, None).await
    }

    async fn launch(&self, name: &str, park: bool, stall: bool, seed: Option<SocketAddr>) -> Node {
        let addr_file = self.directory.path().join(format!("{name}.addr"));
        let output = std::fs::File::create(self.directory.path().join(format!("{name}.out")))
            .expect("node output");
        let mut command = Command::new(std::env::current_exe().expect("test executable"));
        command
            .args(["--exact", NODE, "--ignored", "--nocapture"])
            .env(DB_ENV, self.db())
            .env(STORAGE_ENV, &self.storage.url)
            .env(LOG_ENV, &self.log)
            .env(ADDR_ENV, &addr_file)
            .env(PARK_ENV, if park { "1" } else { "0" })
            .env(STALL_ENV, if stall { "1" } else { "0" })
            .env(crate::support::CLUSTER_ENV, crate::support::cluster_id())
            .stdin(Stdio::null())
            .stdout(output.try_clone().expect("node output"))
            .stderr(output);
        if let Some(seed) = seed {
            command.env(SEEDS_ENV, seed.to_string());
        }
        if let Some(namespace) = &self.storage.namespace {
            command.env(NAMESPACE_ENV, namespace);
        }
        let mut child = command.spawn().expect("spawn node");
        let addrs = tokio::time::timeout(EVENT_LIMIT, async {
            loop {
                if let Some(status) = child.try_wait().expect("node status") {
                    panic!("{name} exited with {status} before becoming ready");
                }
                if let Ok(addrs) = AddrFile::read(&addr_file) {
                    return addrs;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("{name} did not become ready"));
        Node {
            child,
            http: addrs.http,
            gossip: addrs.fabric_gossip,
        }
    }
}

async fn post(node: &Node, path: &str) {
    let response = reqwest::Client::builder()
        .no_proxy()
        .build()
        .expect("client")
        .post(format!("http://{}{path}", node.http))
        .send()
        .await
        .expect("request");
    assert_eq!(
        response.status(),
        200,
        "{path}: {:?}",
        response.text().await
    );
}

async fn emit(node: &Node, from: u64, count: u64) {
    post(node, &format!("/emit/{from}/{count}")).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_processes_sharing_storage_run_each_durable_subscriber_once() {
    each_subscriber_runs_once(&Shared::new()).await;
}

pub(super) async fn each_subscriber_runs_once(shared: &Shared) {
    let first = shared.spawn("first", false, None).await;
    let second = shared.spawn("second", false, None).await;
    emit(&first, 0, 20).await;
    wait_for(&shared.log, "every delivery of 20 events runs", |log| {
        (0..20).all(|n| count(log, "ledger", n) >= 1 && count(log, "mailer", n) >= 1)
    })
    .await;
    // 共享存储里没有未结束的记录时，任何重复接纳的投递都已执行并写过日志。
    drained(&[first.http, second.http], 40).await;
    for n in 0..20 {
        assert_eq!(count(&shared.log, "ledger", n), 1, "ledger {n}");
        assert_eq!(count(&shared.log, "mailer", n), 1, "mailer {n}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_delivery_interrupted_by_a_crash_runs_after_restart() {
    crashed_delivery_runs_after_restart(&Shared::new()).await;
}

pub(super) async fn crashed_delivery_runs_after_restart(shared: &Shared) {
    let crashed = shared.spawn("crashed", true, None).await;
    emit(&crashed, 0, 1).await;
    wait_for(&shared.log, "the ledger starts and parks", |log| {
        count(log, "parked", 0) == 1
    })
    .await;
    drop(crashed);

    let restarted = shared.spawn("restarted", false, None).await;
    let pid = restarted.child.id();
    wait_for(
        &shared.log,
        "the restarted process runs the ledger",
        |log| count(log, "ledger", 0) == 1,
    )
    .await;
    let ran = lines(&shared.log)
        .into_iter()
        .find(|(kind, n, _)| kind == "ledger" && *n == 0)
        .expect("ledger line");
    assert_eq!(ran.2, pid);
}

/// 运行过 `kind n` 的进程 pid，每行一个。
fn runners(log: &Path, kind: &str, n: u64) -> Vec<u32> {
    let lines = lines(log).into_iter();
    lines
        .filter(|(seen, value, _)| seen == kind && *value == n)
        .map(|(_, _, pid)| pid)
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn every_process_subscribers_run_in_both_processes_after_a_within_commit() {
    let shared = Shared::new();
    drop(create_shipments(&sqlite_url(&shared.db()), "shipments").await);
    let first = shared.spawn("first", false, None).await;
    let second = shared.spawn("second", false, first.gossip).await;
    let both = BTreeSet::from([first.child.id(), second.child.id()]);

    // 不带事务的发布直接从发起进程扇出：两个方向都扇到对方后，两个进程互相看到对方的订阅。
    let mut n = 10_000;
    tokio::time::timeout(EVENT_LIMIT, async {
        loop {
            post(&first, &format!("/ship-now/{n}")).await;
            post(&second, &format!("/ship-now/{}", n + 1)).await;
            tokio::time::sleep(Duration::from_millis(100)).await;
            let seen = |n| {
                runners(&shared.log, "everywhere-missing", n)
                    .into_iter()
                    .collect::<BTreeSet<_>>()
            };
            if (10_000..=n).step_by(2).any(|sent| seen(sent) == both)
                && (10_001..=n + 1).step_by(2).any(|sent| seen(sent) == both)
            {
                break;
            }
            n += 2;
        }
    })
    .await
    .unwrap_or_else(|_| {
        panic!(
            "the two processes never formed a mesh; log: {:?}",
            lines(&shared.log)
        )
    });

    post(&first, "/ship/500").await;
    wait_for(
        &shared.log,
        "both processes run the every_process subscriber",
        |log| {
            runners(log, "everywhere-visible", 500)
                .into_iter()
                .collect::<BTreeSet<_>>()
                == both
        },
    )
    .await;
    // `Shipped` 没有 durable 订阅者，`.within` 只留一条提交后派发的记录；它恰好执行一次，扇出就只有一次。
    let dispatched = drained(&[first.http, second.http], 1).await;
    assert_eq!(
        dispatched, 1,
        "the after-commit record ran {dispatched} times"
    );
    let mut ran = runners(&shared.log, "everywhere-visible", 500);
    ran.sort_unstable();
    assert_eq!(
        ran,
        both.into_iter().collect::<Vec<_>>(),
        "each process runs it exactly once"
    );
    assert_eq!(count(&shared.log, "everywhere-missing", 500), 0);
}
