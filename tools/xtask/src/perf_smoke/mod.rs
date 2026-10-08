//! release 末尾的短时性能冒烟：本机 release 构建跑 3 次 `kxed-gates --single-process`、16KiB 通道对照与十二个 N=1 性能面，
//! 用同轮比值对照 `verdict::CEILINGS`，S16 另按 `SURFACE_BUDGET`，结尾输出 `PERF_SMOKE PASS` 或 `PERF_SMOKE FAIL`。

mod report;
#[cfg(test)]
mod tests;
mod verdict;

pub(crate) use report::{Check, Report};

use crate::support;
use anyhow::{bail, Context, Result};
use report::GateRun;
use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Mutex;

const SURFACES: [&str; 12] = [
    "S1", "S2", "S3", "S4", "S5", "S7", "S9", "S10", "S13", "S15", "S16", "S25",
];
/// B 系列是单次测量，单轮波动达 30% 以上；比值取 3 次中位数，数值门槛按多数通过，与上限的定法一致。
const GATE_RUNS: usize = 3;
/// 没有对照实现、按每事件预算判定的面。
const BUDGETED: [&str; 1] = ["S16"];
/// 基线比较只在显式设置时启用；冒烟只按同轮比值判定，不读写历史记录。
pub(crate) const BASELINE_VARIABLES: [&str; 3] = [
    "KXED_BENCH_BASELINE",
    "KXED_BENCH_RECORD",
    "KXED_BENCH_BASELINE_TOLERANCE",
];
/// verify-all 在同一进程里调用 release，冒烟结束后从这里取走逐项判定写进记录。
static LAST_REPORT: Mutex<Option<Report>> = Mutex::new(None);

/// 取走最近一次冒烟的逐项判定；构建失败等没有跑到判定的情况返回 None。
pub(crate) fn take_report() -> Option<Report> {
    LAST_REPORT.lock().ok()?.take()
}

fn keep_report(report: Report) {
    if let Ok(mut slot) = LAST_REPORT.lock() {
        *slot = Some(report);
    }
}

pub fn run() -> Result<()> {
    drop(take_report());
    let root = support::workspace_root();
    support::run(Command::new("cargo").current_dir(&root).args([
        "build",
        "--locked",
        "--release",
        "-p",
        "kxed-bench",
        "--bin",
        "kxed-gates",
        "--bin",
        "kxed-surfaces",
    ]))?;
    let release = support::target_directory(&root)?.join("release");
    let mut failures = Vec::new();
    let mut gate_ratios = Vec::new();
    let mut gate_checks = Vec::new();
    let mut hosts = Vec::new();
    let mut rate_failed_runs = 0;
    for ordinal in 1..=GATE_RUNS {
        let mut gates = bench(&release, "kxed-gates");
        gates.arg("--single-process");
        let (gates_ok, gates_out) = capture(&mut gates)?;
        let outcome = report::gate_run(gates_ok, &gates_out);
        match &outcome {
            GateRun::Passed => {}
            GateRun::RateOnly(_) => rate_failed_runs += 1,
            GateRun::Contract(found) => failures.extend(
                found
                    .iter()
                    .map(|failure| format!("kxed-gates run {ordinal} contract: {failure}")),
            ),
        }
        gate_checks.push(report::gate_check(ordinal, &outcome));
        gate_ratios.extend(verdict::gates(&gates_out));
        hosts.extend(verdict::host_rate(&gates_out));
    }
    if !verdict::majority_passed(rate_failed_runs, GATE_RUNS) {
        failures.push(format!("kxed-gates --single-process missed a rate floor in {rate_failed_runs} of {GATE_RUNS} runs"));
    } else if rate_failed_runs > 0 {
        println!("kxed-gates --single-process missed a rate floor in {rate_failed_runs} of {GATE_RUNS} runs; the majority passed, judged like the median ratios");
    }
    let mut channel = bench(&release, "kxed-gates");
    channel
        .args([
            "--channel-control".to_owned(),
            verdict::CHANNEL_PAYLOAD.to_string(),
            verdict::CHANNEL_WINDOW.to_string(),
        ])
        .env_remove("KXED_CHANNEL_DURATION_MS");
    let (channel_ok, channel_out) = capture(&mut channel)?;
    if !channel_ok {
        failures.push("kxed-gates --channel-control did not finish".to_owned());
    }
    let (mut surfaces_ok, surfaces_out) = capture(&mut surfaces_command(&release, &SURFACES))?;
    let mut budget_out = surfaces_out.clone();
    let mut rerun_checks = Vec::new();
    if let Some(rerun) = verdict::retriable_surfaces(&surfaces_out, &BUDGETED) {
        println!("budget or overload-recovery FAIL on the first run; rerunning {rerun:?} once to tell host load from a regression");
        rerun_checks = report::rerun_checks(&surfaces_out, &rerun);
        let rerun: Vec<&str> = rerun.iter().map(String::as_str).collect();
        let (retry_ok, retry_out) = capture(&mut surfaces_command(&release, &rerun))?;
        surfaces_ok = retry_ok && passed(&retry_out);
        if rerun.iter().any(|surface| BUDGETED.contains(surface)) {
            budget_out = retry_out;
        }
    } else {
        surfaces_ok &= passed(&surfaces_out);
    }
    if !surfaces_ok {
        failures.push("kxed-surfaces did not print SURFACES PASS".to_owned());
    }
    failures.extend(verdict::budgets(&budget_out, &BUDGETED));
    let mut ratios = verdict::medians(gate_ratios);
    ratios.extend(verdict::channel(&channel_out));
    ratios.extend(verdict::surfaces(&surfaces_out));
    ratios.extend(verdict::host_normalised(hosts, &surfaces_out));
    let mut checks = verdict::judge(&ratios, verdict::CEILINGS);
    checks.extend(rerun_checks);
    println!("--- perf-smoke ---");
    checks.iter().for_each(|check| println!("{}", check.line()));
    failures
        .iter()
        .for_each(|failure| println!("FAIL {failure}"));
    let above: Vec<String> = checks
        .iter()
        .filter(|check| check.verdict == "FAIL")
        .map(Check::line)
        .collect();
    failures.splice(0..0, above);
    checks.extend(gate_checks);
    checks.extend(report::budget_checks(&budget_out, &BUDGETED));
    let clean = failures.is_empty();
    let summary = failures.join("; ");
    keep_report(Report { checks, failures });
    if clean {
        println!("PERF_SMOKE PASS");
        return Ok(());
    }
    println!("PERF_SMOKE FAIL");
    bail!("perf-smoke FAIL: {summary}")
}

fn surfaces_command(release: &Path, surfaces: &[&str]) -> Command {
    let mut command = bench(release, "kxed-surfaces");
    command
        .args(surfaces)
        .env("KXED_SURFACES_N", "1")
        .env("KXED_SURFACES_SECS", "2")
        .env("KXED_SURFACES_REPS", "3")
        .env("KXED_BENCH_LAUNCHER", "local");
    command
}

fn passed(stdout: &str) -> bool {
    stdout.lines().any(|line| line == "SURFACES PASS")
}

fn bench(release: &Path, binary: &str) -> Command {
    let mut command = Command::new(release.join(binary));
    command.current_dir(support::workspace_root());
    for variable in BASELINE_VARIABLES {
        command.env_remove(variable);
    }
    command
}

/// 输出边打印边收集：性能面一次要跑几分钟，静默等待看不出卡在哪一面。
fn capture(command: &mut Command) -> Result<(bool, String)> {
    println!("+ {}", support::command_display(command));
    let mut child = command
        .stdout(Stdio::piped())
        .spawn()
        .with_context(|| format!("could not run {}", support::command_display(command)))?;
    let stdout = child
        .stdout
        .take()
        .context("benchmark stdout is not piped")?;
    let mut collected = String::new();
    for line in BufReader::new(stdout).lines() {
        let line = line?;
        println!("{line}");
        collected.push_str(&line);
        collected.push('\n');
    }
    Ok((child.wait()?.success(), collected))
}
