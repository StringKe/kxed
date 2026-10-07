//! release 末尾的短时性能冒烟：本机 release 构建跑 3 次 `kxed-gates --single-process`、16KiB 通道对照与八个 N=1 性能面，
//! 用同轮比值对照 `verdict::CEILINGS`，S16 另按 `SURFACE_BUDGET`，结尾输出 `PERF_SMOKE PASS` 或 `PERF_SMOKE FAIL`。

#[cfg(test)]
mod tests;
mod verdict;

use crate::support;
use anyhow::{bail, Context, Result};
use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::{Command, Stdio};

const SURFACES: [&str; 8] = ["S1", "S2", "S3", "S5", "S7", "S10", "S15", "S16"];
/// B 系列是单次测量，单轮波动达 30% 以上；比值取 3 次中位数，绝对门槛按多数通过，与上限的定法一致。
const GATE_RUNS: usize = 3;
/// 没有对照实现、按每事件预算判定的面。
const BUDGETED: [&str; 1] = ["S16"];
/// 基线比较只在显式设置时启用；冒烟只按同轮比值判定，不读写历史记录。
const BASELINE_VARIABLES: [&str; 3] = [
    "KXED_BENCH_BASELINE",
    "KXED_BENCH_RECORD",
    "KXED_BENCH_BASELINE_TOLERANCE",
];

pub fn run() -> Result<()> {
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
    let mut gate_failed_runs = 0;
    for _ in 0..GATE_RUNS {
        let mut gates = bench(&release, "kxed-gates");
        gates.arg("--single-process");
        let (gates_ok, gates_out) = capture(&mut gates)?;
        if !gates_ok || !gates_out.lines().any(|line| line == "GATES PASS") {
            gate_failed_runs += 1;
        }
        gate_ratios.extend(verdict::gates(&gates_out));
    }
    if !verdict::majority_passed(gate_failed_runs, GATE_RUNS) {
        failures.push(format!("kxed-gates --single-process did not print GATES PASS in {gate_failed_runs} of {GATE_RUNS} runs"));
    } else if gate_failed_runs > 0 {
        println!("kxed-gates --single-process failed {gate_failed_runs} of {GATE_RUNS} runs; the majority passed, judged like the median ratios");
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
    let mut budget_failures = verdict::budgets(&surfaces_out, &BUDGETED);
    if !budget_failures.is_empty() {
        println!("budget FAIL on the first run; rerunning {BUDGETED:?} once to tell host load from a regression");
        let (retry_ok, retry_out) = capture(&mut surfaces_command(&release, &BUDGETED))?;
        if verdict::only_budget_failures(&surfaces_out, &BUDGETED) {
            surfaces_ok = retry_ok && passed(&retry_out);
        }
        budget_failures = verdict::budgets(&retry_out, &BUDGETED);
    } else {
        surfaces_ok &= passed(&surfaces_out);
    }
    if !surfaces_ok {
        failures.push("kxed-surfaces did not print SURFACES PASS".to_owned());
    }
    failures.extend(budget_failures);
    let mut ratios = verdict::medians(gate_ratios);
    ratios.extend(verdict::channel(&channel_out));
    ratios.extend(verdict::surfaces(&surfaces_out));
    let (within, lines) = verdict::judge(&ratios, verdict::CEILINGS);
    println!("--- perf-smoke ---");
    lines.iter().for_each(|line| println!("{line}"));
    failures
        .iter()
        .for_each(|failure| println!("FAIL {failure}"));
    if within && failures.is_empty() {
        println!("PERF_SMOKE PASS");
        return Ok(());
    }
    println!("PERF_SMOKE FAIL");
    bail!("perf-smoke found a ratio above its ceiling or a failed benchmark run")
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
