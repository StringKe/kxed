//! 需要独立内核与时钟的场景：四台 QEMU guest 由 `cargo xtask vm up` 准备，编排进程在控制机 guest 上运行。
//! 环境没起或缺 qemu 时记 UNKNOWN，口径与 ssh 放置的分区一致。

use super::task::task_evidence;
use crate::support::evidence::Evidence;
use crate::vm;
use anyhow::{bail, Context, Result};
use std::process::Command;

const SUSPEND_PASS: &str = "VM_SUSPEND PASS";
const SUSPEND_SKIP: &str = "VM_SUSPEND=SKIP";
const DATABASE: &str = "KXED_BENCH_TASK_DATABASE_URL";
/// 与 docker 放置同一组后端；TiDB 走 MySQL 协议，URL 取自测试变量里的专用 bench 库。
/// Redis 与 Valkey 用控制机 guest 上的实例，见 `vm::key_value_url`。
const BACKENDS: [(&str, &str, &str); 5] = [
    ("pg", "pg", DATABASE),
    ("mysql", "mysql", DATABASE),
    ("tidb", "pg", "KXED_BENCH_SURFACES_TASK_TIDB_URL"),
    ("redis", "redis", ""),
    ("valkey", "valkey", ""),
];
const MODES: [(&str, &str); 2] = [
    ("--partition", "TASK_PARTITION"),
    ("--datasource-partition", "TASK_DATASOURCE_PARTITION"),
];

pub fn suspend_evidence() -> Result<Evidence> {
    if let Some(reason) = vm::unavailable() {
        return Ok(Evidence::Unknown(reason));
    }
    let (success, output) =
        vm::run_on_controller("kxed-resident-orchestrator", &["vm-suspend"], &[])?;
    suspend_verdict(success, &output)
}

pub(super) fn suspend_verdict(success: bool, output: &str) -> Result<Evidence> {
    let lines = || output.lines().map(str::trim);
    if let Some(line) = lines().find(|line| line.starts_with(SUSPEND_SKIP)) {
        return Ok(Evidence::Unknown(format!("vm-suspend did not run: {line}")));
    }
    if !success {
        bail!("kxed-resident-orchestrator vm-suspend exited with a failure");
    }
    if !lines().any(|line| line == SUSPEND_PASS) {
        bail!("kxed-resident-orchestrator vm-suspend exited without {SUSPEND_PASS}");
    }
    Ok(Evidence::Pass)
}

/// 五个后端各跑 Fabric 分区与数据源分区；SQL 的 URL 来自 `services env`，换成宿主别名后 guest 才连得上。
pub fn task_partition_evidence() -> Result<Evidence> {
    if let Some(reason) = vm::unavailable() {
        return Ok(Evidence::Unknown(reason));
    }
    let mut unknown = Vec::new();
    for (backend, bench, variable) in BACKENDS {
        let url = match vm::key_value_url(bench) {
            Some(url) => url,
            None => vm::guest_url(&service_url(bench, variable)?),
        };
        for (flag, label) in MODES {
            println!("--- task-partition-vm {backend} {flag} ---");
            let environment = [(DATABASE.to_owned(), url.clone())];
            let (success, output) =
                vm::run_on_controller("kxed-task-orchestrator", &[flag], &environment)?;
            let verdict = task_evidence(label, success, &output)
                .with_context(|| format!("task-partition-vm {backend} {flag}"))?;
            if let Evidence::Unknown(reason) = verdict {
                unknown.push(format!("{backend}: {reason}"));
            }
        }
    }
    Ok(if unknown.is_empty() {
        Evidence::Pass
    } else {
        Evidence::Unknown(unknown.join("; "))
    })
}

fn service_url(bench: &str, variable: &str) -> Result<String> {
    let output = crate::support::output(
        Command::new(std::env::current_exe()?).args(["services", "env", "--bench", bench]),
    )?;
    parse_export(&String::from_utf8_lossy(&output.stdout), variable)
        .with_context(|| format!("`services env --bench {bench}` did not print {variable}"))
}

/// 输出行形如 `export NAME='VALUE'`。
pub(super) fn parse_export(text: &str, name: &str) -> Option<String> {
    let prefix = format!("export {name}=");
    text.lines()
        .find_map(|line| line.strip_prefix(&prefix))
        .map(|value| value.trim_matches('\'').to_owned())
}
