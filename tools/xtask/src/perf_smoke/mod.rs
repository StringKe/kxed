//! release 末尾的短时性能冒烟：本机 release 构建跑 3 次 `kxed-gates --single-process`、16KiB 通道对照与十二个 N=1 性能面，
//! 用比值对照 `verdict::CEILINGS`（S9、S13 只在校准画像上判定），S16 另按 `SURFACE_BUDGET`，结尾输出 `PERF_SMOKE PASS`、`FAIL` 或 `UNKNOWN`（非校准画像上有未判定项）。
//! `--one-vcpu` 在限 1 个 CPU 的 Linux 容器里跑同一组测量，对照 `verdict::ONE_VCPU_CEILINGS`，没有上限时结论为 UNKNOWN，`FAIL_RATE` 只记 INFO（见 `report::gate_check`）。

mod judge;
#[cfg(test)]
mod judge_tests;
mod launcher;
mod profile;
mod report;
#[cfg(test)]
mod report_tests;
#[cfg(test)]
mod tests;
mod verdict;

pub use launcher::USAGE;
pub(crate) use report::{Check, Report};

use crate::support;
use anyhow::{bail, Context, Result};
use judge::{Conclusion, Measured};
use launcher::{Launcher, Mode};
use std::io::{BufRead, BufReader};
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

pub fn run_host() -> Result<()> {
    run_in(&Mode::Host)
}

pub fn run(args: Vec<String>) -> Result<()> {
    run_in(&launcher::parse(&args)?)
}

fn run_in(mode: &Mode) -> Result<()> {
    drop(take_report());
    let launcher = Launcher::prepare(mode)?;
    let mut gates = Vec::with_capacity(GATE_RUNS);
    for _ in 0..GATE_RUNS {
        gates.push(capture(&mut launcher.command(
            "kxed-gates",
            &["--single-process".to_owned()],
            &[],
            &BASELINE_VARIABLES,
        ))?);
    }
    let channel_args = [
        "--channel-control".to_owned(),
        verdict::CHANNEL_PAYLOAD.to_string(),
        verdict::CHANNEL_WINDOW.to_string(),
    ];
    let channel_removed = [
        BASELINE_VARIABLES.as_slice(),
        &["KXED_BENCH_GATES_CHANNEL_CONTROL_DURATION_MS"][..],
    ]
    .concat();
    let channel =
        capture(&mut launcher.command("kxed-gates", &channel_args, &[], &channel_removed))?;
    let surfaces = capture(&mut surfaces_command(&launcher, &SURFACES))?;
    let rerun = match verdict::retriable_surfaces(&surfaces.1, &BUDGETED) {
        Some(rerun) => {
            println!("budget or overload-recovery FAIL on the first run; rerunning {rerun:?} once to tell host load from a regression");
            let rerun: Vec<&str> = rerun.iter().map(String::as_str).collect();
            Some(capture(&mut surfaces_command(&launcher, &rerun))?)
        }
        None => None,
    };
    let measured = Measured {
        gates,
        channel,
        surfaces,
        rerun,
    };
    let judged = judge::judge(&measured, mode);
    judged.notes.iter().for_each(|note| println!("{note}"));
    println!("--- perf-smoke ---");
    judged.summary.iter().for_each(|line| println!("{line}"));
    keep_report(judged.report);
    match judged.conclusion {
        Conclusion::Pass => {
            println!("PERF_SMOKE PASS");
            Ok(())
        }
        Conclusion::Fail(summary) => {
            println!("PERF_SMOKE FAIL");
            bail!("perf-smoke FAIL: {summary}")
        }
        Conclusion::Uncalibrated => {
            println!("PERF_SMOKE UNKNOWN");
            bail!("perf-smoke UNKNOWN: the one-vCPU ratios have no calibrated ceilings yet (docs/BENCH.md section 3.10)")
        }
        Conclusion::Unknown(unknown) => {
            println!("PERF_SMOKE UNKNOWN");
            bail!(
                "perf-smoke UNKNOWN: {} not judged on this machine profile (docs/BENCH.md section 3.10)",
                unknown.join(", ")
            )
        }
    }
}

/// 画像不符时未判定的比值与预算项；它们不能随其余项一起记 PASS。
fn unknown_items(checks: &[Check]) -> Vec<String> {
    checks
        .iter()
        .filter(|check| check.verdict == "UNKNOWN")
        .map(|check| check.name.clone())
        .collect()
}

fn surfaces_command(launcher: &Launcher, surfaces: &[&str]) -> Command {
    let args: Vec<String> = surfaces
        .iter()
        .map(|surface| (*surface).to_owned())
        .collect();
    let envs = [
        ("KXED_BENCH_SURFACES_N", "1"),
        ("KXED_BENCH_SURFACES_SECS", "2"),
        ("KXED_BENCH_SURFACES_REPS", "3"),
        ("KXED_BENCH_LAUNCHER", "local"),
    ];
    launcher.command("kxed-surfaces", &args, &envs, &BASELINE_VARIABLES)
}

fn passed(stdout: &str) -> bool {
    stdout.lines().any(|line| line == "SURFACES PASS")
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
