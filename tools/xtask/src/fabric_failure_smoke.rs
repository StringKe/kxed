//! 正式 `kxed-smoke` binary 以 `fabric-failure` feature 构建，ready 之后注入一次 Fabric 自有 task 失败：进程必须不等信号自行停机、以非零码退出，日志带终局失败的来源与原因。

use crate::support::{self, process::ChildGuard};
use anyhow::{Context, Result, bail, ensure};
use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const FAILURE: &str = "smoke-injected Fabric service mesh-loop exited before shutdown";
/// 被测合同就是退出期限：plugin 终局失败后进程须在停机预算内退出，窗口是这个预算加余量。
const EXIT_WINDOW: Duration = Duration::from_secs(20);

pub fn run() -> Result<()> {
    if !cfg!(unix) {
        bail!("fabric-failure-smoke requires POSIX process semantics");
    }
    let binary = build()?;
    let temporary = tempfile::Builder::new()
        .prefix("kxed-fabric-failure-smoke-")
        .tempdir()?;
    let log = temporary.path().join("process.log");
    let result = check(&binary, &log);
    if result.is_err() {
        eprintln!("{}", support::failure_log_tail(&log));
    }
    result?;
    println!(
        "PASS: Fabric task terminal failure exits the kxed-smoke binary non-zero with the cause logged"
    );
    Ok(())
}

fn build() -> Result<PathBuf> {
    let root = support::workspace_root();
    support::run(Command::new("cargo").current_dir(&root).args([
        "build",
        "--locked",
        "-p",
        "kxed-smoke",
        "--features",
        "fabric-failure",
    ]))?;
    Ok(support::target_directory(&root)?
        .join("debug")
        .join("kxed-smoke"))
}

fn check(binary: &Path, log: &Path) -> Result<()> {
    ensure!(binary.is_file(), "missing binary: {}", binary.display());
    let stdout = File::create(log)?;
    let stderr = stdout.try_clone()?;
    let mut process = Command::new(binary)
        .current_dir(log.parent().context("process log has no directory")?)
        .env_clear()
        .env("SMOKE_FABRIC_FAILURE", FAILURE)
        .env("KXED__SERVER__HTTP__BIND", "127.0.0.1:0")
        .env("KXED__SERVER__TCP__BIND", "127.0.0.1:0")
        .env("KXED__SERVER__UDP__BIND", "127.0.0.1:0")
        .env("KXED__FABRIC__CLUSTER__BIND", "127.0.0.1:0")
        .env("KXED__FABRIC__GOSSIP__BIND", "127.0.0.1:0")
        .stdout(Stdio::from(stdout))
        .stderr(Stdio::from(stderr))
        .spawn()
        .map(ChildGuard::new)
        .with_context(|| format!("could not launch {}", binary.display()))?;
    let started = Instant::now();
    let status = loop {
        if let Some(status) = process.try_wait()? {
            break status;
        }
        ensure!(
            started.elapsed() < EXIT_WINDOW,
            "kxed-smoke kept running {}s after the injected Fabric failure",
            EXIT_WINDOW.as_secs()
        );
        std::thread::sleep(Duration::from_millis(50));
    };
    ensure!(
        !status.success(),
        "kxed-smoke exited with {status} after a Fabric task failure"
    );
    let output = std::fs::read_to_string(log)?;
    let cause = format!("fabric: {FAILURE}");
    for expected in [
        "injecting Fabric task failure",
        "plugin failed terminally",
        cause.as_str(),
    ] {
        ensure!(output.contains(expected), "process log lacks {expected:?}");
    }
    println!(
        "fabric-failure-smoke: exited with {status} after {:?}",
        started.elapsed()
    );
    Ok(())
}
