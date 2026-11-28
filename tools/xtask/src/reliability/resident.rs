use crate::support::{self, evidence::Evidence};
use anyhow::{bail, Context, Result};
use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};

/// 与放置改动要求的连续 3 次一致：单次通过不能排除时序相关的接管缺陷。
const RUNS: usize = 3;
const PASS_LINE: &str = "RESIDENT PASS";
/// orchestrator 自己跳过的断言。跳过时进程仍以 `RESIDENT PASS` 退出，这里必须折算成 UNKNOWN。
const SKIPPED_ASSERTIONS: &[&str] = &["R6 readyz=SKIP", "R10 partition=SKIP", "R11 partition=SKIP"];

/// 分区注入取决于调用者设置的 launcher 与 netfilter 变量，这里原样继承。
pub fn evidence() -> Result<Evidence> {
    build(&["kxed-resident-orchestrator", "kxed-resident-node"])?;
    let mut unknown = None;
    for run in 1..=RUNS {
        println!("--- resident-orchestrator run {run}/{RUNS} ---");
        let (success, output) = run_release(
            "kxed-resident-orchestrator",
            &[],
            &[("KXED_BENCH_RESIDENT_READYZ", "1")],
        )?;
        let verdict = resident_evidence(success, &output)
            .with_context(|| format!("resident-orchestrator run {run}/{RUNS}"))?;
        if let Evidence::Unknown(reason) = verdict {
            unknown.get_or_insert(reason);
        }
    }
    for mode in ["rolling", "storm", "cold-start", "self-drain"] {
        println!("--- resident-orchestrator {mode} ---");
        let (success, output) = run_release("kxed-resident-orchestrator", &[mode], &[])?;
        let verdict = resident_evidence(success, &output)
            .with_context(|| format!("resident-orchestrator {mode}"))?;
        if let Evidence::Unknown(reason) = verdict {
            unknown.get_or_insert(reason);
        }
    }
    Ok(unknown.map_or(Evidence::Pass, Evidence::Unknown))
}

pub(super) fn build(binaries: &[&str]) -> Result<()> {
    let root = support::workspace_root();
    let mut command = Command::new("cargo");
    command
        .current_dir(&root)
        .args(["build", "--locked", "--release", "-p", "kxed-bench"]);
    for binary in binaries {
        command.args(["--bin", binary]);
    }
    support::run(&mut command)
}

/// 逐行转发 stdout 并收集，返回退出是否成功与完整输出。
pub(super) fn run_release(
    binary: &str,
    args: &[&str],
    env: &[(&str, &str)],
) -> Result<(bool, String)> {
    let root = support::workspace_root();
    let program = support::target_directory(&root)?
        .join("release")
        .join(binary);
    let mut child = Command::new(&program)
        .current_dir(&root)
        .args(args)
        .envs(env.iter().copied())
        .stdout(Stdio::piped())
        .spawn()
        .with_context(|| format!("could not start {}", program.display()))?;
    forward(&mut child, binary)
}

/// 逐行转发已启动子进程的 stdout，等它退出后返回是否成功与完整输出。
pub(super) fn forward(child: &mut Child, label: &str) -> Result<(bool, String)> {
    let stdout = child.stdout.take().context("stdout is piped")?;
    let mut lines = Vec::new();
    for line in BufReader::new(stdout).lines() {
        let line = line.with_context(|| format!("could not read {label} output"))?;
        println!("{line}");
        lines.push(line);
    }
    Ok((child.wait()?.success(), lines.join("\n")))
}

pub(super) fn resident_evidence(success: bool, output: &str) -> Result<Evidence> {
    if !success {
        bail!("kxed-resident-orchestrator exited with a failure");
    }
    if !output.lines().any(|line| line.trim() == PASS_LINE) {
        bail!("kxed-resident-orchestrator exited without {PASS_LINE}");
    }
    let skipped: Vec<&str> = output
        .lines()
        .map(str::trim)
        .filter(|line| {
            SKIPPED_ASSERTIONS
                .iter()
                .any(|prefix| line.starts_with(prefix))
        })
        .collect();
    if skipped.is_empty() {
        return Ok(Evidence::Pass);
    }
    Ok(Evidence::Unknown(format!(
        "resident assertions did not run: {}",
        skipped.join("; ")
    )))
}
