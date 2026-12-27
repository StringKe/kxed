//! 真实信号下的摘流段：SIGTERM 先撤 readiness、业务照常，期间再来一个信号立即强制非零退出；SIGINT 不等摘流延迟。
//! 子进程重新执行本测试二进制的 `signal_entry`，`drain_delay` 取上限 60s，长于 `EVENT_LIMIT`。

use kxed_core::testing::EVENT_LIMIT;
use kxed_runtime::task::AppCtxTasks as _;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::time::Duration;

const DIRECTORY: &str = "KXED_TEST_SIGNAL_CHILD_DIRECTORY";
const DB_URL: &str = "KXED_TEST_SIGNAL_DB_URL";

#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct RetireProbeTask;

impl kxed_runtime::task::TaskSpec for RetireProbeTask {
    type Output = ();
    type Error = kxed_core::AppErr;
    const KEY: u64 = 44_995;
    const NAME: &'static str = "test.shutdown-signal.retire-probe";
    const VERSION: u32 = 1;
    const MODE: kxed_runtime::task::TaskMode = kxed_runtime::task::TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 128;
}

struct RetireExecutedCount(std::sync::Arc<std::sync::atomic::AtomicUsize>);

impl kxed_runtime::task::NormalTask for RetireProbeTask {
    async fn run(self, ctx: &kxed_runtime::task::TaskCtx) -> Result<(), kxed_core::AppErr> {
        use kxed_core::AppCtxAccess as _;
        ctx.require_state::<RetireExecutedCount>()?
            .0
            .fetch_add(1, std::sync::atomic::Ordering::AcqRel);
        Ok(())
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "child process entry of the shutdown_signal tests"]
async fn signal_entry() {
    let directory = PathBuf::from(std::env::var_os(DIRECTORY).expect("set by Child::spawn"));
    let mut config = crate::server::RuntimeConfig::ephemeral()
        .expect("config")
        .with_override("server.shutdown.drain_delay", "60s")
        .expect("override")
        .with_override("server.management.bind", "127.0.0.1:0")
        .expect("override");
    if let Ok(db_url) = std::env::var(DB_URL) {
        config = config
            .with_override("tasks.storage.url", db_url)
            .expect("override")
            .with_override("tasks.storage.poll_interval", "20ms")
            .expect("override");
    }
    let executed = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let executed_for_http = executed.clone();
    let tasks_slot: std::sync::Arc<std::sync::OnceLock<kxed_runtime::task::TaskService>> =
        std::sync::Arc::new(std::sync::OnceLock::new());
    let tasks_for_http = tasks_slot.clone();
    let app = crate::App::new()
        .config(config)
        .provide(RetireExecutedCount(executed))
        .http_router(
            kxed_core::http::Router::new()
                .route("/work", kxed_core::http::get(|| async { "ok" }))
                .route(
                    "/executed",
                    kxed_core::http::get(move || {
                        let count = executed_for_http.clone();
                        async move { count.load(std::sync::atomic::Ordering::Acquire).to_string() }
                    }),
                )
                .route(
                    "/submit",
                    kxed_core::http::post(move || {
                        let tasks = tasks_for_http.clone();
                        async move {
                            let tasks = tasks.get().ok_or_else(|| {
                                (
                                    kxed_core::http::StatusCode::INTERNAL_SERVER_ERROR,
                                    "tasks not initialized".to_owned(),
                                )
                            })?;
                            let handle = tasks.submit(RetireProbeTask).await.map_err(|e| {
                                (
                                    kxed_core::http::StatusCode::INTERNAL_SERVER_ERROR,
                                    e.to_string(),
                                )
                            })?;
                            Ok::<_, (kxed_core::http::StatusCode, String)>(handle.id().to_string())
                        }
                    }),
                ),
        );
    let supervised = app.supervise().await.expect("start").expect("serving");
    if let Ok(tasks) = supervised.app().tasks() {
        tasks
            .register_normal::<RetireProbeTask>()
            .expect("register");
        let _ = tasks_slot.set((*tasks).clone());
    }
    let mgmt = supervised
        .management_addr()
        .expect("management addr configured");
    let staged = directory.join("addr.tmp");
    std::fs::write(&staged, format!("{}\n{}", supervised.http_addr(), mgmt)).expect("write addr");
    std::fs::rename(&staged, directory.join("addr")).expect("publish addr");
    supervised.wait().await.expect("shutdown");
}

struct Child {
    process: std::process::Child,
    addr: SocketAddr,
    mgmt: SocketAddr,
    _directory: tempfile::TempDir,
}

impl Child {
    async fn spawn() -> Self {
        Self::spawn_with_db(None).await
    }

    async fn spawn_with_db(db_url: Option<&str>) -> Self {
        let directory = tempfile::tempdir().expect("tempdir");
        let mut command = Command::new(std::env::current_exe().expect("test binary"));
        command
            .args([
                "--exact",
                "tests::shutdown_signal::signal_entry",
                "--ignored",
            ])
            .env(DIRECTORY, directory.path())
            .stdout(Stdio::null());
        if let Some(url) = db_url {
            command.env(DB_URL, url);
        }
        let process = command.spawn().expect("spawn child");
        let (addr, mgmt) = tokio::time::timeout(EVENT_LIMIT, published_addrs(directory.path()))
            .await
            .expect("the child serves in time");
        Self {
            process,
            addr,
            mgmt,
            _directory: directory,
        }
    }

    fn signal(&self, signal: &str) {
        let status = Command::new("kill")
            .args([signal, &self.process.id().to_string()])
            .status()
            .expect("kill");
        assert!(status.success(), "kill {signal}: {status}");
    }

    /// `EVENT_LIMIT` 短于子进程 60s 的摘流延迟：没在期限内退出就是在等摘流延迟。
    async fn exit(&mut self) -> ExitStatus {
        let exited = tokio::time::timeout(EVENT_LIMIT, async {
            loop {
                if let Some(status) = self.process.try_wait().expect("try_wait") {
                    return status;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await;
        exited.unwrap_or_else(|_| {
            let _ = self.process.kill();
            panic!("the child did not exit within EVENT_LIMIT of the signal")
        })
    }

    fn url(&self, path: &str) -> String {
        format!("http://{}{path}", self.addr)
    }

    fn mgmt_url(&self, path: &str) -> String {
        format!("http://{}{path}", self.mgmt)
    }
}

async fn published_addrs(directory: &Path) -> (SocketAddr, SocketAddr) {
    loop {
        if let Ok(text) = std::fs::read_to_string(directory.join("addr")) {
            let mut lines = text.lines();
            let addr = lines.next().expect("http addr").parse().expect("addr");
            let mgmt = lines.next().expect("mgmt addr").parse().expect("mgmt");
            return (addr, mgmt);
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn sigint_shuts_down_without_waiting_for_the_drain_delay() {
    let mut child = Child::spawn().await;
    child.signal("-INT");
    assert!(child.exit().await.success());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn sigterm_withdraws_readiness_keeps_serving_and_a_second_signal_ends_the_delay() {
    let mut child = Child::spawn().await;
    let client = reqwest::Client::new();
    child.signal("-TERM");
    tokio::time::timeout(EVENT_LIMIT, async {
        loop {
            let ready = client
                .get(child.mgmt_url("/readyz"))
                .send()
                .await
                .expect("readyz");
            if ready.status() == 503 && ready.text().await.expect("body").contains("draining") {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("readiness is withdrawn after SIGTERM");
    let work = client.get(child.url("/work")).send().await.expect("work");
    assert_eq!(
        work.status(),
        200,
        "business traffic continues during the drain delay"
    );

    child.signal("-TERM");
    let status = child.exit().await;
    assert_eq!(
        status.code(),
        Some(1),
        "second SIGTERM forces non-zero exit: {status}"
    );
}

#[cfg(feature = "task-sqlite")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn sigterm_retire_stops_claiming_new_tasks_and_locks_drain_resume() {
    let db_dir = tempfile::tempdir().expect("db tempdir");
    let db_path = db_dir.path().join("retire.sqlite");
    let db_url = format!("sqlite://{}?mode=rwc", db_path.display());

    let mut retiring = Child::spawn_with_db(Some(&db_url)).await;
    let client = reqwest::Client::new();

    retiring.signal("-TERM");
    tokio::time::timeout(EVENT_LIMIT, async {
        loop {
            let ready = client
                .get(retiring.mgmt_url("/readyz"))
                .send()
                .await
                .expect("readyz");
            if ready.status() == 503 && ready.text().await.expect("body").contains("draining") {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("readiness is withdrawn after SIGTERM");

    // 1. 管理端立刻报告 draining=true，POST 幂等，DELETE 和 POST /resume 均返回 409。
    let drain_snap: kxed_runtime::task::TaskDrainStatus = client
        .get(retiring.mgmt_url("/drain/tasks"))
        .send()
        .await
        .expect("GET /drain/tasks")
        .json()
        .await
        .expect("parse drain status");
    assert!(
        drain_snap.draining,
        "GET /drain/tasks must report draining=true immediately after SIGTERM"
    );

    let post_resp = client
        .post(retiring.mgmt_url("/drain/tasks"))
        .send()
        .await
        .expect("POST /drain/tasks");
    assert_eq!(post_resp.status(), 200);

    let del_resp = client
        .delete(retiring.mgmt_url("/drain/tasks"))
        .send()
        .await
        .expect("DELETE /drain/tasks");
    assert_eq!(
        del_resp.status(),
        409,
        "DELETE /drain/tasks must return 409 while retiring"
    );

    let resume_resp = client
        .post(retiring.mgmt_url("/drain/tasks/resume"))
        .send()
        .await
        .expect("POST /drain/tasks/resume");
    assert_eq!(
        resume_resp.status(),
        409,
        "POST /drain/tasks/resume must return 409 while retiring"
    );

    // 2. HTTP 照常服务：提交新任务写入共享库，但退场进程绝不领取。
    let submit = client
        .post(retiring.url("/submit"))
        .send()
        .await
        .expect("POST /submit");
    assert_eq!(
        submit.status(),
        200,
        "HTTP must continue accepting writes during drain_delay"
    );

    tokio::time::sleep(Duration::from_millis(250)).await;
    let executed: usize = client
        .get(retiring.url("/executed"))
        .send()
        .await
        .expect("GET /executed")
        .text()
        .await
        .expect("executed body")
        .parse()
        .expect("parse count");
    assert_eq!(
        executed, 0,
        "retiring instance must not claim new tasks during drain_delay"
    );

    // 3. 健康接手进程启动后成功领取并执行该任务，退场进程计数仍为 0。
    let mut healthy = Child::spawn_with_db(Some(&db_url)).await;
    tokio::time::timeout(EVENT_LIMIT, async {
        loop {
            let count: usize = client
                .get(healthy.url("/executed"))
                .send()
                .await
                .expect("GET healthy /executed")
                .text()
                .await
                .expect("body")
                .parse()
                .expect("parse");
            if count >= 1 {
                return;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("healthy instance should claim and execute the submitted task");

    let retiring_after: usize = client
        .get(retiring.url("/executed"))
        .send()
        .await
        .expect("GET retiring /executed")
        .text()
        .await
        .expect("body")
        .parse()
        .expect("parse");
    assert_eq!(retiring_after, 0);

    retiring.signal("-TERM");
    let _ = retiring.exit().await;
    healthy.signal("-INT");
    assert!(healthy.exit().await.success());
}
