//! C5b 磁盘写满：Task 的 SQLite 库所在卷被写满，`write` 立即返回 ENOSPC。

mod node;
mod volume;

use crate::support::{self, process};
use crate::task_cluster_smoke::spawn::build_example;
use anyhow::{bail, ensure, Result};
use node::Node;
use std::time::{Duration, Instant};
use volume::Volume;

/// 立即报错的上限，远小于 `node::ADMISSION_TIMEOUT`，超过说明写入在阻塞而不是报错。
const REJECT_BOUND: Duration = Duration::from_secs(2);
const SLEEP_MS: u64 = 50;
const REJECTIONS_WANTED: usize = 3;
/// 已有 WAL 空间可能吸收前几次提交，观察窗口留足。
const REJECT_WINDOW: Duration = Duration::from_secs(30);
const RECOVERY_WINDOW: Duration = Duration::from_secs(20);

pub fn run() -> Result<()> {
    let binary = build_example()?;
    let volume = Volume::create()?;
    let logs = tempfile::Builder::new()
        .prefix("kxed-disk-full-")
        .tempdir()?;
    let database = volume.dir().join("tasks.sqlite");
    let mut node = Node::spawn(&binary, logs.path(), &database)?;
    if let Err(error) = scenario(&mut node, &volume) {
        process::force_cleanup(&mut node.process);
        eprintln!("=== Node Log ===\n{}", support::failure_log_tail(&node.log));
        return Err(error);
    }
    println!("PASS: disk-full");
    Ok(())
}

fn scenario(node: &mut Node, volume: &Volume) -> Result<()> {
    node.wait_ready()?;
    let id = accepted(node)?;
    node.wait_succeeded(&id, SLEEP_MS, RECOVERY_WINDOW)?;
    let failures_before = node.storage_failures()?;

    volume.fill()?;
    assert_rejected_immediately(node)?;
    node.ensure_running()?;
    node.require_probe("/healthz")?;
    node.require_probe("/readyz")?;
    let failures_after = node.storage_failures()?;
    ensure!(
        failures_after > failures_before,
        "Task storage failure counters stayed at {failures_before} after ENOSPC"
    );

    volume.free()?;
    let id = accepted_within(node, RECOVERY_WINDOW)?;
    node.wait_succeeded(&id, SLEEP_MS, RECOVERY_WINDOW)?;
    node.require_probe("/readyz")?;
    process::stop_cleanly(&mut node.process, Duration::from_secs(20))
}

fn accepted(node: &Node) -> Result<String> {
    let (status, _, body) = node.submit(SLEEP_MS)?;
    ensure!(status == 200, "baseline submit returned {status}");
    task_id(body)
}

fn task_id(body: Option<serde_json::Value>) -> Result<String> {
    body.and_then(|value| value["id"].as_str().map(str::to_owned))
        .ok_or_else(|| anyhow::anyhow!("submit response carried no task id"))
}

fn assert_rejected_immediately(node: &Node) -> Result<()> {
    let deadline = Instant::now() + REJECT_WINDOW;
    let mut rejected = 0;
    while rejected < REJECTIONS_WANTED {
        ensure!(
            Instant::now() < deadline,
            "only {rejected} of {REJECTIONS_WANTED} submits were rejected within {REJECT_WINDOW:?} of ENOSPC"
        );
        let (status, elapsed, body) = node.submit(SLEEP_MS)?;
        match status {
            200 => std::thread::sleep(Duration::from_millis(100)),
            _ if storage_failed(status, body.as_ref()) => {
                ensure!(
                    elapsed < REJECT_BOUND,
                    "ENOSPC submit took {elapsed:?}, expected an immediate error under {REJECT_BOUND:?}"
                );
                rejected += 1;
            }
            other => {
                bail!("ENOSPC submit returned {other}, expected 200, 503 or 504 commit_unknown")
            }
        }
    }
    Ok(())
}

/// 语句已经发出后失败时存储报告确认未知，示例回带 TaskId 的 504，同样是立即失败。
fn storage_failed(status: u16, body: Option<&serde_json::Value>) -> bool {
    status == 503 || (status == 504 && body.is_some_and(|body| body["error"] == "commit_unknown"))
}

fn accepted_within(node: &Node, within: Duration) -> Result<String> {
    let deadline = Instant::now() + within;
    loop {
        let (status, _, body) = node.submit(SLEEP_MS)?;
        if status == 200 {
            return task_id(body);
        }
        ensure!(
            storage_failed(status, body.as_ref()) && Instant::now() < deadline,
            "submit returned {status} {within:?} after space was freed"
        );
        std::thread::sleep(Duration::from_millis(200));
    }
}
