//! `verify-all` 的 `readme-consumer` 阶段：基于本地打包产出的 `.crate`（零 `third_party/` 补丁）
//! 生成、构建并启动 README「快速开始」工程，请求 `GET /` 验证 200 与干净停机。

use crate::protocol::http;
use crate::support;
use crate::support::evidence::{Evidence, StepRecord};
use crate::support::ports::Ports;
use crate::support::process::{self, ChildGuard};
use anyhow::{ensure, Context, Result};
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

const READY_LIMIT: Duration = Duration::from_secs(60);
const STOP_LIMIT: Duration = Duration::from_secs(20);

pub fn recorded() -> StepRecord {
    let started = Instant::now();
    let command = "cargo xtask readme-consumer --out <dir>".to_owned();
    let outcome = evidence();
    StepRecord::from_outcome(
        "readme-consumer",
        command,
        started.elapsed().as_secs_f64(),
        &outcome,
    )
}

fn evidence() -> Result<Evidence> {
    let out = tempfile::Builder::new()
        .prefix("kxed-readme-consumer-")
        .tempdir()?;
    super::generate(out.path(), false, None)?;
    build_and_serve(out.path())?;
    Ok(Evidence::Pass)
}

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
