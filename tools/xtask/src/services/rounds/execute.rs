use super::super::commands::{planned_images, steps, teardown};
use super::super::{images, load_secrets, variables, Kv, Round, Secrets, Sql};
use super::{Selection, Spec, Target, ROUNDS};
use crate::support::{self, evidence::StepRecord, evidence::Verdict};
use anyhow::{bail, Result};
use std::process::Command;
use std::time::Instant;

/// 每轮的测试变量与 `services env` 同源，本轮后端所在的维度取该后端，其余维度取默认值。
pub(in crate::services) fn environment(
    target: Target,
    secrets: &Secrets,
) -> Vec<(&'static str, String)> {
    let round = Round {
        sql: match target {
            Target::Sql(sql) => sql,
            _ => Sql::Pg,
        },
        kv: match target {
            Target::Kv(kv) => kv,
            _ => Kv::Redis,
        },
        s3: match target {
            Target::S3(s3) => Some(s3),
            _ => None,
        },
        bench: None,
    };
    variables(&round, secrets)
}

pub(in crate::services) fn run_plan(plan: &[(&'static Spec, Target)]) -> Result<()> {
    let records = execute(plan)?;
    let failed = records
        .iter()
        .filter(|record| record.verdict != Verdict::Pass)
        .count();
    if failed > 0 {
        bail!("{failed} of {} rounds failed", records.len());
    }
    Ok(())
}

/// verify-all 的轮次阶段：给定的每个后端都跑一遍它参与的轮次，另跑拓扑与检索引擎轮次，逐轮记录而不在首个失败处停止。
/// `.env` 没有对象存储密钥时 S3 轮次记为 UNKNOWN，其余轮次照常运行。
pub(crate) fn run_recorded(targets: &[Target]) -> Result<Vec<StepRecord>> {
    let mut flagged = targets.to_vec();
    let mut missing = Vec::new();
    if let Err(error) = load_secrets()?.require_s3() {
        for target in targets
            .iter()
            .filter(|target| matches!(target, Target::S3(_)))
        {
            missing.push(StepRecord {
                name: format!("upload-s3 {}", target.label()),
                verdict: Verdict::Unknown,
                seconds: 0.0,
                detail: format!("{error:#}"),
                command: format!("cargo xtask services rounds {}", flag(*target)),
            });
        }
        flagged.retain(|target| !matches!(target, Target::S3(_)));
    }
    let mut records = execute(&recorded_plan(flagged)?)?;
    records.extend(missing);
    Ok(records)
}

/// 按后端选中的轮次之后，追加只能 `--only` 选择的轮次：在给定的后端里它参与的每一个上各跑一次，一个都不参与时用它的第一个后端。
pub(in crate::services) fn recorded_plan(
    flagged: Vec<Target>,
) -> Result<Vec<(&'static Spec, Target)>> {
    let selection = Selection {
        flagged,
        only: None,
        affected: None,
        list: false,
    };
    let mut plan = selection.plan()?;
    for spec in ROUNDS.iter().filter(|spec| !spec.by_flag) {
        let mut chosen = spec.targets.to_vec();
        chosen.retain(|target| selection.flagged.contains(target));
        if chosen.is_empty() {
            chosen.push(spec.targets[0]);
        }
        plan.extend(chosen.into_iter().map(|target| (spec, target)));
    }
    Ok(plan)
}

fn execute(plan: &[(&'static Spec, Target)]) -> Result<Vec<StepRecord>> {
    images::ensure(&planned_images(plan))?;
    let secrets = load_secrets()?;
    if plan
        .iter()
        .any(|(_, target)| matches!(target, Target::S3(_)))
    {
        secrets.require_s3()?;
    }
    let root = support::workspace_root();
    let mut records = Vec::new();
    for (spec, target) in plan {
        let env = environment(*target, &secrets);
        let started = Instant::now();
        let mut outcome = Ok(());
        for step in steps(spec.name, *target) {
            let mut command = Command::new(step.program);
            command
                .current_dir(&root)
                .args(&step.args)
                .envs(env.iter().map(|(key, value)| (*key, value.as_str())));
            outcome = support::run(&mut command);
            if outcome.is_err() {
                break;
            }
        }
        for step in teardown(spec.name, *target) {
            let stopped = support::run(
                Command::new(step.program)
                    .current_dir(&root)
                    .args(&step.args),
            );
            if outcome.is_ok() {
                outcome = stopped;
            }
        }
        let name = format!("{} {}", spec.name, target.label());
        let seconds = started.elapsed().as_secs_f64();
        let replay = format!(
            "cargo xtask services rounds --only {} {}",
            spec.name,
            flag(*target)
        );
        let record = StepRecord::from_outcome(
            name,
            replay,
            seconds,
            &outcome.map(|()| support::evidence::Evidence::Pass),
        );
        println!("{} {} {seconds:.1}s", record.verdict.label(), record.name);
        records.push(record);
    }
    println!("=== services rounds ===");
    for record in &records {
        println!(
            "{} {} {:.1}s",
            record.verdict.label(),
            record.name,
            record.seconds
        );
        if !record.detail.is_empty() {
            eprintln!("  {}", record.detail);
        }
    }
    Ok(records)
}

fn flag(target: Target) -> String {
    let dimension = match target {
        Target::Sql(_) => "--sql",
        Target::Kv(_) => "--kv",
        Target::S3(_) => "--s3",
    };
    format!("{dimension} {}", target.label())
}
