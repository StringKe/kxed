//! 发布前的可靠性聚合入口：C 系列、Resident 与 Task 分区的多进程场景各跑一次，汇总 PASS、FAIL 与 UNKNOWN。
//! 场景彼此独立且单步耗时长，所以不在首个失败处停止；缺条件的 UNKNOWN 不算通过。

mod fabric;
mod freeze;
mod resident;
mod task;
#[cfg(test)]
mod tests;
mod vm_steps;
use crate::support::evidence::{Evidence, StepRecord};
use crate::{db_outage, fly_cluster, mixed_cluster, rooms_cluster, shutdown_load};
use anyhow::{bail, Result};
use std::time::{Duration, Instant};

pub struct Step {
    pub name: &'static str,
    pub run: fn() -> Result<Evidence>,
}

fn passed(run: fn() -> Result<()>) -> Result<Evidence> {
    run().map(|()| Evidence::Pass)
}

pub fn steps() -> Vec<Step> {
    let mut steps = vec![
        Step {
            name: "freeze-linux",
            run: freeze::evidence,
        },
        Step {
            name: "resident-orchestrator",
            run: resident::evidence,
        },
        Step {
            name: "fabric-over-limit",
            run: fabric::evidence,
        },
        Step {
            name: "task-partition",
            run: task::evidence,
        },
        Step {
            name: "vm-suspend",
            run: vm_steps::suspend_evidence,
        },
        Step {
            name: "task-partition-vm",
            run: vm_steps::task_partition_evidence,
        },
        Step {
            name: "db-outage",
            run: || db_outage::evidence(&[]),
        },
    ];
    #[cfg(unix)]
    steps.extend([
        Step {
            name: "slow-disk",
            run: crate::slow_disk::evidence,
        },
        Step {
            name: "disk-full",
            run: || passed(|| crate::disk_full::run(&[])),
        },
    ]);
    steps.extend([
        Step {
            name: "mixed-cluster",
            run: || passed(mixed_cluster::run),
        },
        Step {
            name: "rooms-cluster",
            run: || passed(rooms_cluster::run),
        },
        Step {
            name: "fly-cluster",
            run: fly_cluster::evidence,
        },
        Step {
            name: "notify-relay",
            run: fly_cluster::notify_relay_evidence,
        },
        Step {
            name: "shutdown-load",
            run: || passed(shutdown_load::run),
        },
        Step {
            name: "upgrade-mix",
            run: crate::upgrade_mix::evidence_from_env,
        },
    ]);
    steps
}

pub fn run(args: Vec<String>) -> Result<()> {
    let all = steps();
    if args.iter().any(|arg| arg == "--list") {
        for step in &all {
            println!("{}", step.name);
        }
        return Ok(());
    }
    let plan = select(&all, &args)?;
    let mut outcomes = Vec::new();
    for step in plan {
        println!("=== reliability {} ===", step.name);
        let started = Instant::now();
        let outcome = (step.run)();
        if let Err(error) = &outcome {
            eprintln!("FAIL {}: {error:#}", step.name);
        }
        outcomes.push((step.name, started.elapsed(), outcome));
    }
    summarize(&outcomes)
}

/// verify-all 的可靠性阶段：全部场景各跑一次并逐个记录，缺条件的场景记为 UNKNOWN。
pub fn run_recorded() -> Vec<StepRecord> {
    steps()
        .iter()
        .map(|step| {
            println!("=== reliability {} ===", step.name);
            let started = Instant::now();
            let outcome = (step.run)();
            StepRecord::from_outcome(
                step.name,
                format!("cargo xtask reliability --only {}", step.name),
                started.elapsed().as_secs_f64(),
                &outcome,
            )
        })
        .collect()
}

pub(super) fn select<'a>(all: &'a [Step], args: &[String]) -> Result<Vec<&'a Step>> {
    match args {
        [] => Ok(all.iter().collect()),
        [flag, name] if flag == "--only" => match all.iter().find(|step| step.name == name) {
            Some(step) => Ok(vec![step]),
            None => bail!("unknown reliability step: {name}; run `--list` for the names"),
        },
        _ => bail!("usage: cargo xtask reliability [--only <step>] [--list]"),
    }
}

pub(super) fn summarize(outcomes: &[(&str, Duration, Result<Evidence>)]) -> Result<()> {
    println!("--- reliability summary ---");
    let mut failed = Vec::new();
    let mut unknown = Vec::new();
    for (name, elapsed, outcome) in outcomes {
        let seconds = elapsed.as_secs_f64();
        match outcome {
            Ok(Evidence::Pass) => println!("PASS {name} {seconds:.0}s"),
            Ok(Evidence::Unknown(reason)) => {
                println!("UNKNOWN {name} {seconds:.0}s {reason}");
                unknown.push(format!("{name} ({reason})"));
            }
            Err(error) => {
                println!("FAIL {name} {seconds:.0}s {error:#}");
                failed.push((*name).to_string());
            }
        }
    }
    if !failed.is_empty() {
        bail!("reliability failed: {}", failed.join(", "));
    }
    if !unknown.is_empty() {
        bail!("reliability incomplete: {}", unknown.join(", "));
    }
    Ok(())
}
