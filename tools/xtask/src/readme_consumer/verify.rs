//! 照抄 README 的工程从 git 解析 kxed，所以只能验证已推送的 commit；未推送或连不上 origin 时 verify-all 记 UNKNOWN，不算 PASS。

use crate::protocol::http;
use crate::support;
use crate::support::evidence::{Evidence, StepRecord};
use crate::support::ports::Ports;
use crate::support::process::{self, ChildGuard};
use anyhow::{ensure, Context, Result};
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

/// 构建已在 `cargo build` 里完成，这里只等进程启动并开始监听。
const READY_LIMIT: Duration = Duration::from_secs(60);
const STOP_LIMIT: Duration = Duration::from_secs(20);

/// verify-all 的 `readme-consumer` 阶段：在仓库外的临时目录按 HEAD 生成「快速开始」工程，构建、启动并请求 `/`。
pub fn recorded() -> StepRecord {
    let started = Instant::now();
    let revision = head();
    let command = format!(
        "cargo xtask readme-consumer --rev {} --out <dir>",
        revision.as_deref().unwrap_or("<HEAD>")
    );
    let outcome = revision.and_then(|revision| evidence(&revision));
    StepRecord::from_outcome(
        "readme-consumer",
        command,
        started.elapsed().as_secs_f64(),
        &outcome,
    )
}

fn head() -> Result<String> {
    let output = support::output(
        Command::new("git")
            .current_dir(support::workspace_root())
            .args(["rev-parse", "HEAD"]),
    )?;
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

fn evidence(revision: &str) -> Result<Evidence> {
    if let Some(reason) = unpublished(revision)? {
        return Ok(Evidence::Unknown(reason));
    }
    let out = tempfile::Builder::new()
        .prefix("kxed-readme-consumer-")
        .tempdir()?;
    super::generate(revision, out.path(), None)?;
    build_and_serve(out.path())?;
    Ok(Evidence::Pass)
}

fn unpublished(revision: &str) -> Result<Option<String>> {
    let root = support::workspace_root();
    let fetch = Command::new("git")
        .current_dir(&root)
        .args(["fetch", "--quiet", "origin"])
        .output()
        .context("could not run git fetch origin")?;
    if !fetch.status.success() {
        return Ok(Some(format!(
            "git fetch origin failed, so whether {revision} is pushed is unknown: {}",
            String::from_utf8_lossy(&fetch.stderr).trim()
        )));
    }
    let branches = support::output(Command::new("git").current_dir(&root).args([
        "branch",
        "--remotes",
        "--contains",
        revision,
    ]))?;
    Ok(unpublished_reason(
        revision,
        &String::from_utf8_lossy(&branches.stdout),
    ))
}

pub(super) fn unpublished_reason(revision: &str, remote_branches: &str) -> Option<String> {
    remote_branches.trim().is_empty().then(|| {
        format!(
            "{revision} is on no branch of origin; push it first, the README project resolves kxed from git"
        )
    })
}

/// 用户照 README 执行的是 `cargo run`；这里拆成构建与启动两步，构建耗时不占就绪等待。
pub(super) fn build_and_serve(out: &Path) -> Result<()> {
    let target = out.join("target");
    support::run(support::standalone_cargo(out, &target).arg("build"))?;
    let manifest: toml::Table = std::fs::read_to_string(out.join("Cargo.toml"))?.parse()?;
    let name = manifest
        .get("package")
        .and_then(|package| package.get("name"))
        .and_then(toml::Value::as_str)
        .context("the README Cargo.toml has no package name")?
        .to_owned();
    let mut ports = Ports::new()?;
    let (http_port, management_port) = (ports.tcp()?, ports.tcp()?);
    drop(ports);
    let child = Command::new(target.join("debug").join(&name))
        .current_dir(out)
        .env("KXED__SERVER__HTTP__BIND", format!("127.0.0.1:{http_port}"))
        .env(
            "KXED__SERVER__MANAGEMENT__BIND",
            format!("127.0.0.1:{management_port}"),
        )
        .spawn()
        .with_context(|| format!("could not start {name}"))?;
    let mut child = ChildGuard::new(child);
    let deadline = Instant::now() + READY_LIMIT;
    loop {
        let answered = http::request_to("127.0.0.1", http_port, "127.0.0.1", "GET", "/", None);
        if let Ok(response) = answered {
            ensure!(
                response.status == 200,
                "GET / on the README project returned {}",
                response.status
            );
            println!(
                "PASS: the README project serves GET / -> {}",
                String::from_utf8_lossy(&response.body).trim()
            );
            break;
        }
        process::ensure_running(&mut child, &name)?;
        ensure!(
            Instant::now() < deadline,
            "{name} did not answer GET / within {}s",
            READY_LIMIT.as_secs()
        );
        std::thread::sleep(Duration::from_millis(100));
    }
    process::stop_cleanly(&mut child, STOP_LIMIT)
}
