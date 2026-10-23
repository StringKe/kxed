use super::commands::{planned_images, steps, teardown};
use super::{affected, images, load_secrets, variables, Kv, Round, Secrets, Sql, S3};
use crate::support::{self, evidence::StepRecord, evidence::Verdict};
use anyhow::{bail, Result};
use std::collections::BTreeSet;
use std::process::Command;
use std::time::Instant;

pub(super) const USAGE: &str = "services rounds [--sql pg|mysql|tidb] [--kv redis|valkey] [--s3 rustfs] [--only <round> | --affected <rev>] [--list]";
const SQL: &[Target] = &[
    Target::Sql(Sql::Pg),
    Target::Sql(Sql::Mysql),
    Target::Sql(Sql::Tidb),
];
const PG: &[Target] = &[Target::Sql(Sql::Pg)];
const KV: &[Target] = &[Target::Kv(Kv::Redis), Target::Kv(Kv::Valkey)];
/// pg 目标连 compose 的共享 `redis`，valkey 目标连 task-valkey。
const PG_VALKEY: &[Target] = &[Target::Sql(Sql::Pg), Target::Kv(Kv::Valkey)];
const SQL_KV: &[Target] = &[
    Target::Sql(Sql::Pg),
    Target::Sql(Sql::Mysql),
    Target::Sql(Sql::Tidb),
    Target::Kv(Kv::Redis),
    Target::Kv(Kv::Valkey),
];
const OBJECT_STORE: &[Target] = &[Target::S3(S3::Rustfs)];
pub(crate) const IMAGE_BUILD: &str =
    "docker compose --profile tools build netfilter valkey-faketime redis-faketime postgres-faketime mysql-faketime tidb-faketime";

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Target {
    Sql(Sql),
    Kv(Kv),
    S3(S3),
}

impl Target {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Sql(Sql::Pg) => "pg",
            Self::Sql(Sql::Mysql) => "mysql",
            Self::Sql(Sql::Tidb) => "tidb",
            Self::Kv(Kv::Redis) => "redis",
            Self::Kv(Kv::Valkey) => "valkey",
            Self::S3(S3::Rustfs) => "rustfs",
        }
    }
}

/// `by_flag` 为 false 的轮次需要额外的 compose profile，手工只能用 `--only` 选择；verify-all 的轮次阶段总是跑它们。
pub(super) struct Spec {
    pub(super) name: &'static str,
    pub(super) targets: &'static [Target],
    by_flag: bool,
}

/// 轮次的唯一来源；session、redis 与 security-shared 不读 SQL 变量，挂在 `--sql pg` 下各跑一次，后两者另在 `--kv valkey` 下跑一次。
pub(super) const ROUNDS: &[Spec] = &[
    spec("task-sql", SQL, true),
    spec("task-sql-pause", SQL, true),
    spec("task-sql-clock", SQL, true),
    spec("task-sql-blackhole", SQL, true),
    spec("resident-sql", SQL, true),
    spec("seaorm", SQL, true),
    spec("seaorm-replica", PG, true),
    spec("auth", SQL, true),
    spec("auth-sql-pause", SQL, true),
    spec("auth-sql-blackhole", SQL, true),
    spec("fly", SQL, true),
    spec("session-sql", SQL, true),
    spec("search-db", SQL, true),
    spec("search-sync", SQL, true),
    spec("notify", SQL, true),
    spec("features", SQL, true),
    spec("settings", SQL, true),
    spec("session", PG, true),
    spec("redis", PG_VALKEY, true),
    spec("security-shared", PG_VALKEY, true),
    spec("plugin-stack", PG, true),
    spec("task-kv", KV, true),
    spec("cache", KV, true),
    spec("event-durable", SQL_KV, true),
    spec("upload-s3", OBJECT_STORE, true),
    spec("search-engines", SQL, false),
    spec("redis-cluster", PG, false),
    spec("redis-sentinel", PG, false),
];

const fn spec(name: &'static str, targets: &'static [Target], by_flag: bool) -> Spec {
    Spec {
        name,
        targets,
        by_flag,
    }
}

#[derive(Debug, Default, PartialEq)]
pub(super) struct Selection {
    pub(super) flagged: Vec<Target>,
    only: Option<String>,
    affected: Option<String>,
    pub(super) list: bool,
}

impl Selection {
    pub(super) fn parse(args: impl IntoIterator<Item = String>) -> Result<Self> {
        let mut selection = Self::default();
        let mut seen = BTreeSet::new();
        let mut args = args.into_iter();
        while let Some(flag) = args.next() {
            if flag == "--list" {
                selection.list = true;
                continue;
            }
            if !matches!(
                flag.as_str(),
                "--sql" | "--kv" | "--s3" | "--only" | "--affected"
            ) {
                bail!("unknown option {flag}; usage: cargo xtask {USAGE}");
            }
            let Some(value) = args.next() else {
                bail!("{flag} requires a value");
            };
            if !seen.insert(flag.clone()) {
                bail!("{flag} given more than once");
            }
            match flag.as_str() {
                "--sql" => selection.flagged.push(Target::Sql(Sql::parse(&value)?)),
                "--kv" => selection.flagged.push(Target::Kv(Kv::parse(&value)?)),
                "--s3" => selection.flagged.push(Target::S3(S3::parse(&value)?)),
                "--affected" => selection.affected = Some(value),
                _ => selection.only = Some(value),
            }
        }
        if selection.only.is_some() && selection.affected.is_some() {
            bail!("--only and --affected cannot be combined");
        }
        if !selection.list
            && selection.flagged.is_empty()
            && selection.only.is_none()
            && selection.affected.is_none()
        {
            bail!("usage: cargo xtask {USAGE}");
        }
        Ok(selection)
    }

    /// 按轮次表的顺序返回要跑的 (轮次, 后端)；`--only` 未给后端时用该轮次的第一个后端。
    pub(super) fn plan(&self) -> Result<Vec<(&'static Spec, Target)>> {
        let Some(only) = &self.only else {
            return Ok(ROUNDS
                .iter()
                .filter(|spec| spec.by_flag)
                .flat_map(|spec| {
                    spec.targets
                        .iter()
                        .filter(|target| self.flagged.contains(target))
                        .map(move |target| (spec, *target))
                })
                .collect());
        };
        let Some(spec) = ROUNDS.iter().find(|spec| spec.name == only) else {
            let names: Vec<_> = ROUNDS.iter().map(|spec| spec.name).collect();
            bail!("unknown round {only}; choose one of: {}", names.join(", "));
        };
        if self.flagged.is_empty() {
            return Ok(vec![(spec, spec.targets[0])]);
        }
        let chosen: Vec<_> = self
            .flagged
            .iter()
            .filter(|target| spec.targets.contains(target))
            .map(|target| (spec, *target))
            .collect();
        if chosen.is_empty() {
            let labels: Vec<_> = spec.targets.iter().map(|target| target.label()).collect();
            bail!("round {} runs only on {}", spec.name, labels.join(", "));
        }
        Ok(chosen)
    }
}

/// 每轮的测试变量与 `services env` 同源，本轮后端所在的维度取该后端，其余维度取默认值。
pub(super) fn environment(target: Target, secrets: &Secrets) -> Vec<(&'static str, String)> {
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

pub(super) fn run(args: Vec<String>) -> Result<()> {
    let selection = Selection::parse(args)?;
    if let Some(rev) = &selection.affected {
        return affected::run(&selection, rev);
    }
    if selection.list {
        for spec in ROUNDS {
            let labels: Vec<_> = spec.targets.iter().map(|target| target.label()).collect();
            let only = if spec.by_flag { "" } else { " (--only)" };
            println!("{} {}{only}", spec.name, labels.join(","));
        }
        return Ok(());
    }
    run_plan(&selection.plan()?)
}

pub(super) fn run_plan(plan: &[(&'static Spec, Target)]) -> Result<()> {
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
pub(super) fn recorded_plan(flagged: Vec<Target>) -> Result<Vec<(&'static Spec, Target)>> {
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
