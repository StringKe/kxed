//! 带负载的 SIGTERM 停机与本地滚动替换：真实 full-backend 进程在持续 HTTP、WebSocket 与在途持久 Task 下按 SPEC 第 13 节的 30 秒窗口以 0 退出，判据与它不代表什么见 `docs/maintainers/RELIABILITY.md`。

pub(crate) mod load;
mod presence;
mod rolling;
mod single;
mod ws;

use crate::rooms_cluster::client::Client;
use crate::rooms_cluster::session_key;
use crate::rooms_cluster::spawn::Cluster;
use crate::support::{self, jwt::Signer, process};
use anyhow::{bail, ensure, Context, Result};
use std::process::{Child, Command};
use std::time::{Duration, Instant};

/// 部署资产给进程的退出窗口，含 SIGTERM 后的摘流等待，见 docs/reference/SPEC.md 第 13 节。
const EXIT_WINDOW: Duration = Duration::from_secs(30);
const RESULT_WINDOW: Duration = Duration::from_secs(30);

pub(crate) struct Fixture {
    client: Client,
    signer: Signer,
    operator: String,
}

pub fn run() -> Result<()> {
    if !cfg!(unix) {
        bail!("shutdown-load requires POSIX signals");
    }
    let root = support::workspace_root();
    support::run(Command::new("cargo").current_dir(&root).args([
        "build",
        "--locked",
        "-p",
        "kxed-example-full-backend",
    ]))?;
    let binary = support::target_directory(&root)?
        .join("debug")
        .join("kxed-example-full-backend");
    let scenarios: [(usize, ScenarioFn); 2] = [(1, single::run), (3, rolling::run)];
    for (count, scenario) in scenarios {
        let temporary = tempfile::Builder::new()
            .prefix("kxed-shutdown-load-")
            .tempdir()?;
        let (signer, key) = Signer::random()?;
        let env = vec![
            ("KXED__AUTH__JWT__SECRET".to_owned(), key),
            (
                "KXED__SESSION__COOKIE__PROTECTION__KEY".to_owned(),
                session_key()?,
            ),
        ];
        let operator = signer.operator()?;
        let fixture = Fixture {
            client: Client::new(&operator),
            signer,
            operator,
        };
        let mut cluster = Cluster::start(&binary, temporary.path(), count, env)?;
        let result = scenario(&fixture, &mut cluster)
            .and_then(|()| crate::rooms_cluster::shutdown(&mut cluster));
        if let Err(error) = result {
            cluster.cleanup();
            for log in cluster.logs() {
                eprintln!(
                    "=== {} ===\n{}",
                    log.display(),
                    support::failure_log_tail(&log)
                );
            }
            return Err(error);
        }
    }
    println!("PASS: shutdown-load");
    Ok(())
}

type ScenarioFn = fn(&Fixture, &mut Cluster) -> Result<()>;

fn sigterm_and_wait(child: &mut Child) -> Result<Duration> {
    process::send_sigterm(child)?;
    let signalled = Instant::now();
    while signalled.elapsed() < EXIT_WINDOW {
        if let Some(status) = child.try_wait()? {
            ensure!(status.success(), "SIGTERM under load returned {status}");
            return Ok(signalled.elapsed());
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    bail!("process did not exit within {EXIT_WINDOW:?} of SIGTERM under load")
}

pub(crate) fn submit_sleep(client: &Client, port: u16, millis: u64) -> Result<String> {
    let response = client.request(port, "POST", &format!("/tasks/sleep?ms={millis}"), None)?;
    let body: serde_json::Value = serde_json::from_slice(&response.body).unwrap_or_default();
    ensure!(
        response.status == 200,
        "Task submit on {port} returned {} {body}",
        response.status
    );
    body["id"]
        .as_str()
        .map(str::to_owned)
        .context("Task submit returned no id")
}

fn wait_status(client: &Client, port: u16, id: &str, expected: &str) -> Result<()> {
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut last = String::new();
    while Instant::now() < deadline {
        let response = client.request(port, "GET", &format!("/tasks/{id}"), None)?;
        last = String::from_utf8_lossy(&response.body).into_owned();
        if response.status == 200 && last.contains(&format!("\"{expected}\"")) {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    bail!("Task {id} did not reach {expected} within 5s: {last}")
}

/// 读到终态才返回；503 与连接失败是接手进程还没就绪或还在恢复，重试到窗口结束。
fn expect_result(client: &Client, port: u16, id: &str, value: u64) -> Result<()> {
    expect_result_for(client, port, id, value, RESULT_WINDOW)
}

pub(crate) fn expect_result_for(
    client: &Client,
    port: u16,
    id: &str,
    value: u64,
    window: Duration,
) -> Result<()> {
    let deadline = Instant::now() + window;
    let mut last = String::new();
    while Instant::now() < deadline {
        if let Ok(response) = client.request(port, "GET", &format!("/tasks/{id}/result"), None) {
            let body: serde_json::Value =
                serde_json::from_slice(&response.body).unwrap_or_default();
            if response.status == 200 {
                ensure!(
                    body["outcome"] == "succeeded" && body["value"] == value,
                    "persistent Task {id} ended as {body}"
                );
                return Ok(());
            }
            last = format!("{} {body}", response.status);
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    bail!("persistent Task {id} had no result within {window:?}: {last}")
}
