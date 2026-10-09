//! 真实进程共享同一个 SQLite Task 存储：两个进程同时领取时每个订阅者只执行一次，
//! 执行中途被 SIGKILL 的投递在租期到期后由重启的进程完成。子进程是本测试 binary 的 `node` 用例。

use super::{app, count, lines, park_ledger, use_log, wait_for, EVENT_LIMIT};
use kxed::app::AddrFile;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

const DB_ENV: &str = "KXED_TEST_DURABLE_DB";
const LOG_ENV: &str = "KXED_TEST_DURABLE_LOG";
const ADDR_ENV: &str = "KXED_TEST_DURABLE_ADDR";
const PARK_ENV: &str = "KXED_TEST_DURABLE_PARK";
const NODE: &str = "durable_event::processes::node";

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "child process entry of the durable_event process tests"]
async fn node() {
    let env = |name| std::env::var_os(name).unwrap_or_else(|| panic!("{name:?} must be set"));
    use_log(PathBuf::from(env(LOG_ENV)));
    if env(PARK_ENV) == "1" {
        park_ledger();
    }
    let addr_file = PathBuf::from(env(ADDR_ENV));
    let running = app(Path::new(&env(DB_ENV)), Some(&addr_file))
        .start()
        .await
        .expect("node start");
    std::future::pending::<()>().await;
    drop(running);
}

struct Node {
    child: Child,
    http: SocketAddr,
}

impl Drop for Node {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

struct Shared {
    directory: tempfile::TempDir,
    log: PathBuf,
}

impl Shared {
    fn new() -> Self {
        let directory = tempfile::tempdir().expect("tempdir");
        let log = directory.path().join("durable.log");
        Self { directory, log }
    }

    async fn spawn(&self, name: &str, park: bool) -> Node {
        let addr_file = self.directory.path().join(format!("{name}.addr"));
        let output = std::fs::File::create(self.directory.path().join(format!("{name}.out")))
            .expect("node output");
        let mut child = Command::new(std::env::current_exe().expect("test executable"))
            .args(["--exact", NODE, "--ignored", "--nocapture"])
            .env(DB_ENV, self.directory.path().join("tasks.sqlite"))
            .env(LOG_ENV, &self.log)
            .env(ADDR_ENV, &addr_file)
            .env(PARK_ENV, if park { "1" } else { "0" })
            .stdin(Stdio::null())
            .stdout(output.try_clone().expect("node output"))
            .stderr(output)
            .spawn()
            .expect("spawn node");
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
        }
    }
}

async fn emit(node: &Node, from: u64, count: u64) {
    let response = reqwest::Client::builder()
        .no_proxy()
        .build()
        .expect("client")
        .post(format!("http://{}/emit/{from}/{count}", node.http))
        .send()
        .await
        .expect("emit request");
    assert_eq!(response.status(), 200, "{:?}", response.text().await);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_processes_sharing_storage_run_each_durable_subscriber_once() {
    let shared = Shared::new();
    let first = shared.spawn("first", false).await;
    let second = shared.spawn("second", false).await;
    emit(&first, 0, 20).await;
    wait_for(&shared.log, "every delivery of 20 events runs", |log| {
        (0..20).all(|n| count(log, "ledger", n) >= 1 && count(log, "mailer", n) >= 1)
    })
    .await;
    // 另一个进程发出的哨兵跑完时，前 20 个事件的任何重复投递也早已轮到。
    emit(&second, 1000, 1).await;
    wait_for(&shared.log, "the sentinel runs", |log| {
        count(log, "ledger", 1000) == 1 && count(log, "mailer", 1000) == 1
    })
    .await;
    for n in 0..20 {
        assert_eq!(count(&shared.log, "ledger", n), 1, "ledger {n}");
        assert_eq!(count(&shared.log, "mailer", n), 1, "mailer {n}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_delivery_interrupted_by_a_crash_runs_after_restart() {
    let shared = Shared::new();
    let crashed = shared.spawn("crashed", true).await;
    emit(&crashed, 0, 1).await;
    wait_for(&shared.log, "the ledger starts and parks", |log| {
        count(log, "parked", 0) == 1
    })
    .await;
    drop(crashed);

    let restarted = shared.spawn("restarted", false).await;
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
