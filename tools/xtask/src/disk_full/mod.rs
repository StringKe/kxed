//! C5b 磁盘写满：Task 存储所在的卷被写满。对象是本机 SQLite 文件，或 PostgreSQL、MySQL、Redis、Valkey 专用容器的数据目录
//! （`write` 立即返回 ENOSPC），以及开 binlog 的 MySQL 与 PD 加 TiKV 拓扑的 TiDB（服务器让写入等空间，由 admission 期限截断）；
//! 每个后端可以单独运行。

mod backend;
mod node;
mod volume;

use crate::support::idempotent::{self, classify, Keys, Submitted, Tally, Unconfirmed};
use crate::support::{self, process};
use crate::task_cluster_smoke::spawn::build_example;
use anyhow::{bail, ensure, Result};
use backend::{Disk, Form};
use node::{sleep_path, Node};
use std::path::Path;
use std::time::{Duration, Instant};

const SLEEP_MS: u64 = 50;
const REJECTIONS_WANTED: usize = 3;
/// 存储错误的 warn 由非阻塞写入线程落到日志文件，读日志时留出刷出的时间。
const LOG_WINDOW: Duration = Duration::from_secs(2);
const STORAGE_WARN: &str = "Task storage backend call failed";

/// 不带参数时依次跑全部后端；带后端名时只跑这些。
pub fn run(names: &[String]) -> Result<()> {
    backend::validate(names)?;
    let binary = build_example()?;
    for name in backend::NAMES {
        if names.is_empty() || names.iter().any(|selected| selected == name) {
            let started = Instant::now();
            run_backend(&binary, name)?;
            println!(
                "PASS: disk-full {name} {:.0}s",
                started.elapsed().as_secs_f64()
            );
        }
    }
    Ok(())
}

fn run_backend(binary: &Path, name: &str) -> Result<()> {
    let (disk, form) = Disk::create(name)?;
    let logs = tempfile::Builder::new()
        .prefix("kxed-disk-full-")
        .tempdir()?;
    let mut node = Node::spawn(binary, logs.path(), &disk.storage_url())?;
    if let Err(error) = scenario(&mut node, &disk, form) {
        process::force_cleanup(&mut node.process);
        eprintln!("=== Node Log ===\n{}", support::failure_log_tail(&node.log));
        if let Some(log) = disk.server_log() {
            eprintln!("=== {name} Log ===\n{log}");
        }
        return Err(error.context(format!("disk-full {name}")));
    }
    Ok(())
}

fn scenario(node: &mut Node, volume: &Disk, form: Form) -> Result<()> {
    let keys = Keys::new("disk-full")?;
    let recovery = form.recovery_window();
    node.wait_ready()?;
    let id = accepted(node, &keys)?;
    node.wait_succeeded(&id, SLEEP_MS, recovery)?;
    let failures_before = node.storage_failures()?;

    volume.fill()?;
    let unconfirmed = assert_rejected(node, &keys, form)?;
    node.ensure_running()?;
    node.require_probe("/healthz")?;
    node.require_probe("/readyz")?;
    let failures_after = node.storage_failures()?;
    ensure!(
        failures_after > failures_before,
        "Task storage failure counters stayed at {failures_before} after the volume filled"
    );

    volume.free()?;
    let freed = Instant::now();
    let path = sleep_path(SLEEP_MS);
    let id = idempotent::resubmit(&keys.next(), &path, recovery, |path, key| {
        node.post_keyed(path, key)
    })?;
    let recovered = freed.elapsed();
    node.wait_succeeded(&id, SLEEP_MS, recovery)?;
    let tally = reconcile(node, &unconfirmed, recovery)?;
    node.require_probe("/readyz")?;
    expect_logged(&node.log, STORAGE_WARN, LOG_WINDOW)?;
    println!(
        "disk-full recovered_after={}ms {tally}",
        recovered.as_millis()
    );
    process::stop_cleanly(&mut node.process, Duration::from_secs(20))
}

fn accepted(node: &Node, keys: &Keys) -> Result<String> {
    let (status, _, body) = node.submit(SLEEP_MS, &keys.next())?;
    match classify(Some(status), &body) {
        Submitted::Accepted(id) => Ok(id),
        _ => bail!("baseline submit returned {status} {body}"),
    }
}

/// 返回带 TaskId 的 504：语句已经发出后失败时存储报告确认未知，同样是有界失败，恢复后按原键对账。
fn assert_rejected(node: &Node, keys: &Keys, form: Form) -> Result<Vec<Unconfirmed>> {
    let (bound, window) = (form.reject_bound(), form.reject_window());
    let deadline = Instant::now() + window;
    let (mut rejected, mut absorbed, mut slowest) = (0, 0, Duration::ZERO);
    let mut unconfirmed = Vec::new();
    while rejected < REJECTIONS_WANTED {
        ensure!(
            Instant::now() < deadline,
            "only {rejected} of {REJECTIONS_WANTED} submits were rejected within {window:?} of filling the volume"
        );
        let key = keys.next();
        let (status, elapsed, body) = node.submit(SLEEP_MS, &key)?;
        match classify(Some(status), &body) {
            Submitted::Accepted(_) => {
                absorbed += 1;
                std::thread::sleep(Duration::from_millis(100));
            }
            outcome @ (Submitted::Unavailable | Submitted::CommitUnknown(_)) => {
                ensure!(
                    elapsed < bound,
                    "{form:?} disk-full submit took {elapsed:?}, expected a bounded error under {bound:?}"
                );
                slowest = slowest.max(elapsed);
                if let Submitted::CommitUnknown(candidate) = outcome {
                    let path = sleep_path(SLEEP_MS);
                    unconfirmed.push(Unconfirmed {
                        key,
                        path,
                        candidate,
                    });
                }
                rejected += 1;
            }
            _ => bail!(
                "disk-full submit returned {status} {body}, expected 200, 503 or 504 task_commit_unknown"
            ),
        }
    }
    println!(
        "disk-full full: form={form:?} accepted_before_rejections={absorbed} rejected={rejected} with_task_id={} slowest_rejection={}ms",
        unconfirmed.len(),
        slowest.as_millis()
    );
    Ok(unconfirmed)
}

/// 每个 504 用原键重提：重提的 Task 必须成功，候选 id 要么就是它，要么查不到。
fn reconcile(node: &Node, unconfirmed: &[Unconfirmed], within: Duration) -> Result<Tally> {
    let mut tally = Tally::default();
    for entry in unconfirmed {
        let id = idempotent::resubmit(&entry.key, &entry.path, within, |path, key| {
            node.post_keyed(path, key)
        })?;
        node.wait_succeeded(&id, SLEEP_MS, within)?;
        let settled = idempotent::resolve(&entry.candidate, &id, within, |id| node.lookup(id))?;
        tally.record(settled);
    }
    Ok(tally)
}

fn expect_logged(log: &Path, needle: &str, within: Duration) -> Result<()> {
    let deadline = Instant::now() + within;
    loop {
        if std::fs::read_to_string(log).is_ok_and(|text| text.contains(needle)) {
            return Ok(());
        }
        ensure!(
            Instant::now() < deadline,
            "{} does not contain {needle:?}",
            log.display()
        );
        std::thread::sleep(Duration::from_millis(100));
    }
}
