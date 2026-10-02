mod advisory;
mod assets;
mod browser;
mod doctest;
mod steps;
#[cfg(test)]
mod tests;

use crate::support;
use anyhow::{bail, Result};
use std::process::Command;
use std::time::{Duration, Instant};
use steps::{Action, Step};

pub fn run(args: Vec<String>) -> Result<()> {
    run_steps("gate", steps::all(), args)
}

pub fn release(args: Vec<String>) -> Result<()> {
    run_steps("release", steps::release(), args)
}

fn run_steps(command: &str, all: Vec<Step>, args: Vec<String>) -> Result<()> {
    if args.iter().any(|arg| arg == "--list") {
        for step in &all {
            println!("{}", step.name);
        }
        return Ok(());
    }
    let plan = plan(&all, &args)?;
    if plan.is_empty() {
        bail!("no {command} step selected");
    }
    execute(command, plan)
}

/// `--from` 与 `--only` 存在的理由是门禁很贵：一处失败修好之后重跑整条会白烧几十分钟。
fn plan<'a>(all: &'a [Step], args: &[String]) -> Result<Vec<&'a Step>> {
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
                    vec![&all[at]]
                };
                index += 1;
            }
            other => bail!("unknown gate option: {other}"),
        }
        index += 1;
    }
    Ok(selected)
}

fn position(all: &[Step], name: &str) -> Result<usize> {
    all.iter()
        .position(|step| step.name == name)
        .ok_or_else(|| anyhow::anyhow!("unknown gate step: {name}; run `--list` for the names"))
}

fn execute(command: &str, plan: Vec<&Step>) -> Result<()> {
    let total = plan.len();
    let mut timings = Vec::new();
    for (ordinal, step) in plan.iter().enumerate() {
        println!("=== [{}/{total}] {} ===", ordinal + 1, step.name);
        let started = Instant::now();
        let outcome = invoke(step);
        let elapsed = started.elapsed();
        timings.push((step.name, elapsed, outcome.is_ok()));
        if let Err(error) = outcome {
            report(command, &timings);
            eprintln!("FAIL at {}: {error:#}", step.name);
            eprintln!("resume with: cargo xtask {command} --from {}", step.name);
            bail!("{command} failed at {}", step.name);
        }
    }
    report(command, &timings);
    Ok(())
}

fn invoke(step: &Step) -> Result<()> {
    match &step.action {
        Action::InProcess(run) => run(),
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

fn report(command: &str, timings: &[(&str, Duration, bool)]) {
    println!("--- {command} summary ---");
    let mut total = Duration::ZERO;
    for (name, elapsed, passed) in timings {
        total += *elapsed;
        let verdict = if *passed { "PASS" } else { "FAIL" };
        println!("{verdict} {name} {:.0}s", elapsed.as_secs_f64());
    }
    println!("total {:.0}s", total.as_secs_f64());
}
