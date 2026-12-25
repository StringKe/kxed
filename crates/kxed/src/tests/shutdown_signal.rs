//! 真实信号下的摘流段：SIGTERM 先撤 readiness、业务照常，期间再来一个信号立即强制非零退出；SIGINT 不等摘流延迟。
//! 子进程重新执行本测试二进制的 `signal_entry`，`drain_delay` 取上限 60s，长于 `EVENT_LIMIT`。

use kxed_core::testing::EVENT_LIMIT;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::time::Duration;

const DIRECTORY: &str = "KXED_TEST_SIGNAL_CHILD_DIRECTORY";

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "child process entry of the shutdown_signal tests"]
async fn signal_entry() {
    let directory = PathBuf::from(std::env::var_os(DIRECTORY).expect("set by Child::spawn"));
    let config = crate::server::RuntimeConfig::ephemeral()
        .expect("config")
        .with_override("server.shutdown.drain_delay", "60s")
        .expect("override");
    let supervised = crate::App::new()
        .config(config)
        .http_router(
            kxed_core::http::Router::new().route("/work", kxed_core::http::get(|| async { "ok" })),
        )
        .supervise()
        .await
        .expect("start")
        .expect("serving");
    let staged = directory.join("addr.tmp");
    std::fs::write(&staged, supervised.http_addr().to_string()).expect("write addr");
    std::fs::rename(&staged, directory.join("addr")).expect("publish addr");
    supervised.wait().await.expect("shutdown");
}

struct Child {
    process: std::process::Child,
    addr: SocketAddr,
    _directory: tempfile::TempDir,
}

impl Child {
    async fn spawn() -> Self {
        let directory = tempfile::tempdir().expect("tempdir");
        let process = Command::new(std::env::current_exe().expect("test binary"))
            .args([
                "--exact",
                "tests::shutdown_signal::signal_entry",
                "--ignored",
            ])
            .env(DIRECTORY, directory.path())
            .stdout(Stdio::null())
            .spawn()
            .expect("spawn child");
        let addr = tokio::time::timeout(EVENT_LIMIT, published_addr(directory.path()))
            .await
            .expect("the child serves in time");
        Self {
            process,
            addr,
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
}

async fn published_addr(directory: &Path) -> SocketAddr {
    loop {
        if let Ok(addr) = std::fs::read_to_string(directory.join("addr")) {
            return addr.parse().expect("addr");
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
                .get(child.url("/readyz"))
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
