mod advisory;
mod assets;
mod backend_clippy;
#[cfg(test)]
mod backend_clippy_tests;
mod browser;
mod deploy_static;
pub(crate) mod deploy_template;
mod doctest;
mod loom;
mod msrv;
pub(crate) mod preflight;
mod rpc_targets;
pub(crate) mod steps;
#[cfg(test)]
mod tests;
mod vite;
mod windows;

use crate::doctor::{self, Purpose};
use crate::support::{self, evidence::StepRecord, evidence::Verdict};
use anyhow::{Result, bail};
use std::process::Command;
use std::time::{Duration, Instant};
use steps::{Action, Step};

pub fn run(args: Vec<String>) -> Result<()> {
    run_steps("gate", steps::all(), args, |plan| {
        preflight::scrub_git_repo_env();
        preflight::scrub_test_services();
        doctor::check(
            Purpose::Gate,
            &names(plan),
            preflight::needs_smoke_ports(plan),
        )
    })
}

pub fn release(args: Vec<String>) -> Result<()> {
    run_steps("release", steps::release(), args, |plan| {
        doctor::check(Purpose::Release, &names(plan), false)
    })
}

/// verify-all 的 gate 与 release 阶段：同样在首个失败处停止，之后的步骤记为 UNKNOWN。
pub(crate) fn run_recorded(release: bool) -> Result<Vec<StepRecord>> {
    let (command, all, purpose) = if release {
        ("release", steps::release(), Purpose::Release)
    } else {
        ("gate", steps::all(), Purpose::Gate)
    };
    let plan: Vec<&Step> = all.iter().collect();
    if !release {
        preflight::scrub_git_repo_env();
        preflight::scrub_test_services();
    }
    doctor::check(purpose, &names(&plan), !release)?;
    Ok(execute_recorded(command, &plan, invoke))
}

/// 计划内的步骤名，并发组同时列出组名与子步骤名。
pub(crate) fn names<'a>(plan: &[&'a Step]) -> Vec<&'a str> {
    plan.iter()
        .flat_map(|step| std::iter::once(step.name).chain(parts(step).iter().map(|part| part.name)))
        .collect()
}

pub(crate) fn run_steps(
    command: &str,
    all: Vec<Step>,
    args: Vec<String>,
    preflight: impl FnOnce(&[&Step]) -> Result<()>,
) -> Result<()> {
    if args.iter().any(|arg| arg == "--list") {
        for step in &all {
            println!("{}", step.name);
            for part in parts(step) {
                println!("  {}", part.name);
            }
        }
        return Ok(());
    }
    let plan = plan(&all, &args)?;
    if plan.is_empty() {
        bail!("no {command} step selected");
    }
    preflight(plan.as_slice())?;
    execute(command, plan)
}

/// `--from` 与 `--only` 用于局部重跑：并发组里的子步骤可用 `--only` 单独运行，`--from` 子步骤从它所在的组开始。
pub(crate) fn plan<'a>(all: &'a [Step], args: &[String]) -> Result<Vec<&'a Step>> {
    let mut selected: Vec<&Step> = all.iter().collect();
    let mut index = 0;
    while index < args.len() {
        let flag = args[index].as_str();
        match flag {
            "--from" | "--only" => {
                let name = args
                    .get(index + 1)
                    .ok_or_else(|| anyhow::anyhow!("{flag} requires a step name"))?;
                let at = position(all, name)?;
                selected = if flag == "--from" {
                    all[at..].iter().collect()
                } else {
                    let step = &all[at];
                    vec![
                        parts(step)
                            .iter()
                            .find(|part| part.name == name)
                            .unwrap_or(step),
                    ]
                };
                index += 1;
            }
            other => bail!("unknown gate option: {other}"),
        }
        index += 1;
    }
    Ok(selected)
}

/// 返回名为 `name` 的顶层步骤，或包含同名子步骤的并发组的下标。
fn position(all: &[Step], name: &str) -> Result<usize> {
    all.iter()
        .position(|step| step.name == name || parts(step).iter().any(|part| part.name == name))
        .ok_or_else(|| anyhow::anyhow!("unknown gate step: {name}; run `--list` for the names"))
}

fn parts(step: &Step) -> &[Step] {
    match &step.action {
        Action::Concurrent(parts) => parts,
        _ => &[],
    }
}

fn execute(command: &str, plan: Vec<&Step>) -> Result<()> {
    let records = execute_recorded(command, &plan, invoke);
    if let Some(failed) = records
        .iter()
        .find(|record| record.verdict == Verdict::Fail)
    {
        eprintln!("FAIL at {}: {}", failed.name, failed.detail);
        eprintln!("resume with: cargo xtask {command} --from {}", failed.name);
        bail!("{command} failed at {}", failed.name);
    }
    Ok(())
}

/// 逐步执行并记录；首个失败之后的步骤跳过运行并记为 UNKNOWN，结论不会被误读成全绿。
pub(crate) fn execute_recorded(
    command: &str,
    plan: &[&Step],
    invoke: impl Fn(&Step) -> Result<()>,
) -> Vec<StepRecord> {
    let total = plan.len();
    let mut records: Vec<StepRecord> = Vec::new();
    let mut failed: Option<&str> = None;
    for (ordinal, step) in plan.iter().enumerate() {
        let replay = format!("cargo xtask {command} --only {}", step.name);
        if let Some(at) = failed {
            records.push(StepRecord {
                name: step.name.to_owned(),
                verdict: Verdict::Unknown,
                seconds: 0.0,
                detail: format!("not run after {at} failed"),
                command: replay,
            });
            continue;
        }
        println!("=== [{}/{total}] {} ===", ordinal + 1, step.name);
        let started = Instant::now();
        let outcome = invoke(step).map(|()| support::evidence::Evidence::Pass);
        let record =
            StepRecord::from_outcome(step.name, replay, started.elapsed().as_secs_f64(), &outcome);
        if record.verdict == Verdict::Fail {
            failed = Some(step.name);
        }
        records.push(record);
    }
    report(command, &records);
    records
}

fn invoke(step: &Step) -> Result<()> {
    match &step.action {
        Action::InProcess(run) => run(),
        Action::Concurrent(parts) => invoke_concurrently(parts),
        Action::Spawn {
            program,
            args,
            cwd,
            env,
        } => {
            let root = support::workspace_root();
            let mut command = Command::new(program);
            command.current_dir(cwd.map_or(root.clone(), |path| root.join(path)));
            command.args(*args);
            for (key, value) in *env {
                command.env(key, value);
            }
            support::run(&mut command)
        }
    }
}

/// 等全部子步骤结束再汇总，一个失败不打断其余子步骤，单次运行给出全部失败。
fn invoke_concurrently(parts: &[Step]) -> Result<()> {
    let outcomes: Vec<(&str, Duration, Result<()>)> = std::thread::scope(|scope| {
        let handles: Vec<_> = parts
            .iter()
            .map(|part| {
                scope.spawn(move || {
                    let started = Instant::now();
                    let outcome = invoke(part);
                    (started.elapsed(), outcome)
                })
            })
            .collect();
        parts
            .iter()
            .zip(handles)
            .map(|(part, handle)| {
                let (elapsed, outcome) = handle
                    .join()
                    .unwrap_or_else(|_| (Duration::ZERO, Err(anyhow::anyhow!("panicked"))));
                (part.name, elapsed, outcome)
            })
            .collect()
    });
    let mut failures = Vec::new();
    for (name, elapsed, outcome) in outcomes {
        let verdict = if outcome.is_ok() { "PASS" } else { "FAIL" };
        println!("{verdict} {name} {:.0}s", elapsed.as_secs_f64());
        if let Err(error) = outcome {
            failures.push(format!("{name}: {error:#}"));
        }
    }
    if !failures.is_empty() {
        bail!("{}", failures.join("\n"));
    }
    Ok(())
}

fn report(command: &str, records: &[StepRecord]) {
    println!("--- {command} summary ---");
    let mut total = 0.0;
    for record in records
        .iter()
        .filter(|record| record.seconds > 0.0 || record.verdict != Verdict::Unknown)
    {
        total += record.seconds;
        println!(
            "{} {} {:.0}s",
            record.verdict.label(),
            record.name,
            record.seconds
        );
    }
    println!("total {total:.0}s");
}
