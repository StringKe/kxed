use super::commands::{required_images, steps};
use super::{load_secrets, variables, Kv, Round, Secrets, Sql};
use crate::support;
use anyhow::{bail, Result};
use std::collections::BTreeSet;
use std::process::Command;
use std::time::Instant;

pub(super) const USAGE: &str =
    "services rounds [--sql pg|mysql|tidb] [--kv redis|valkey] [--only <round>] [--list]";
const SQL: &[Target] = &[
    Target::Sql(Sql::Pg),
    Target::Sql(Sql::Mysql),
    Target::Sql(Sql::Tidb),
];
const PG_MYSQL: &[Target] = &[Target::Sql(Sql::Pg), Target::Sql(Sql::Mysql)];
const PG: &[Target] = &[Target::Sql(Sql::Pg)];
const KV: &[Target] = &[Target::Kv(Kv::Redis), Target::Kv(Kv::Valkey)];
const IMAGE_BUILD: &str = "docker compose --profile tools build netfilter valkey-faketime";

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Target {
    Sql(Sql),
    Kv(Kv),
}

impl Target {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Sql(Sql::Pg) => "pg",
            Self::Sql(Sql::Mysql) => "mysql",
            Self::Sql(Sql::Tidb) => "tidb",
            Self::Kv(Kv::Redis) => "redis",
            Self::Kv(Kv::Valkey) => "valkey",
        }
    }
}

/// `by_flag` 为 false 的轮次需要额外的 compose profile，只能用 `--only` 显式选择。
pub(super) struct Spec {
    pub(super) name: &'static str,
    targets: &'static [Target],
    by_flag: bool,
}

/// 轮次的唯一来源；session、redis 与 security-shared 不读 SQL 变量，挂在 `--sql pg` 下各跑一次。
pub(super) const ROUNDS: &[Spec] = &[
    spec("task-sql", SQL, true),
    spec("task-sql-pause", PG_MYSQL, true),
    spec("seaorm", SQL, true),
    spec("auth", SQL, true),
    spec("fly", SQL, true),
    spec("search-db", SQL, true),
    spec("search-sync", SQL, true),
    spec("session", PG, true),
    spec("redis", PG, true),
    spec("security-shared", PG, true),
    spec("plugin-stack", PG, true),
    spec("task-kv", KV, true),
    spec("cache", KV, true),
    spec("search-engines", PG, false),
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
    sql: Option<Sql>,
    kv: Option<Kv>,
    only: Option<String>,
    list: bool,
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
            if !matches!(flag.as_str(), "--sql" | "--kv" | "--only") {
                bail!("unknown option {flag}; usage: cargo xtask {USAGE}");
            }
            let Some(value) = args.next() else {
                bail!("{flag} requires a value");
            };
            if !seen.insert(flag.clone()) {
                bail!("{flag} given more than once");
            }
            match flag.as_str() {
                "--sql" => selection.sql = Some(Sql::parse(&value)?),
                "--kv" => selection.kv = Some(Kv::parse(&value)?),
                _ => selection.only = Some(value),
            }
        }
        let chosen = selection.sql.is_some() || selection.kv.is_some() || selection.only.is_some();
        if !selection.list && !chosen {
            bail!("usage: cargo xtask {USAGE}");
        }
        Ok(selection)
    }

    /// 按轮次表的顺序返回要跑的 (轮次, 后端)；`--only` 未给后端时用该轮次的第一个后端。
    pub(super) fn plan(&self) -> Result<Vec<(&'static Spec, Target)>> {
        let flagged: Vec<Target> = self
            .sql
            .map(Target::Sql)
            .into_iter()
            .chain(self.kv.map(Target::Kv))
            .collect();
        let Some(only) = &self.only else {
            return Ok(ROUNDS
                .iter()
                .filter(|spec| spec.by_flag)
                .flat_map(|spec| {
                    spec.targets
                        .iter()
                        .filter(|target| flagged.contains(target))
                        .map(move |target| (spec, *target))
                })
                .collect());
        };
        let Some(spec) = ROUNDS.iter().find(|spec| spec.name == only) else {
            let names: Vec<_> = ROUNDS.iter().map(|spec| spec.name).collect();
            bail!("unknown round {only}; choose one of: {}", names.join(", "));
        };
        if flagged.is_empty() {
            return Ok(vec![(spec, spec.targets[0])]);
        }
        let chosen: Vec<_> = flagged
            .into_iter()
            .filter(|target| spec.targets.contains(target))
            .map(|target| (spec, target))
            .collect();
        if chosen.is_empty() {
            let labels: Vec<_> = spec.targets.iter().map(|target| target.label()).collect();
            bail!("round {} runs only on {}", spec.name, labels.join(", "));
        }
        Ok(chosen)
    }
}

impl Sql {
    pub(super) fn parse(value: &str) -> Result<Self> {
        match value {
            "pg" => Ok(Self::Pg),
            "mysql" => Ok(Self::Mysql),
            "tidb" => Ok(Self::Tidb),
            other => bail!("--sql accepts pg, mysql or tidb, not {other}"),
        }
    }
}

impl Kv {
    pub(super) fn parse(value: &str) -> Result<Self> {
        match value {
            "redis" => Ok(Self::Redis),
            "valkey" => Ok(Self::Valkey),
            other => bail!("--kv accepts redis or valkey, not {other}"),
        }
    }
}

/// 每轮的测试变量与 `services env` 同源，SQL 与 KV 两维各取本轮后端，另一维取默认值。
pub(super) fn environment(target: Target, secrets: &Secrets) -> Vec<(&'static str, String)> {
    let round = Round {
        sql: match target {
            Target::Sql(sql) => sql,
            Target::Kv(_) => Sql::Pg,
        },
        kv: match target {
            Target::Kv(kv) => kv,
            Target::Sql(_) => Kv::Redis,
        },
        bench: None,
    };
    variables(&round, secrets)
}

/// 计划内全部轮次所需的本地镜像，按首次出现的顺序去重。
pub(super) fn planned_images(plan: &[(&'static Spec, Target)]) -> Vec<&'static str> {
    let mut images = Vec::new();
    for image in plan.iter().flat_map(|(spec, _)| required_images(spec.name)) {
        if !images.contains(image) {
            images.push(*image);
        }
    }
    images
}

pub(super) fn run(args: Vec<String>) -> Result<()> {
    let selection = Selection::parse(args)?;
    if selection.list {
        for spec in ROUNDS {
            let labels: Vec<_> = spec.targets.iter().map(|target| target.label()).collect();
            let only = if spec.by_flag { "" } else { " (--only)" };
            println!("{} {}{only}", spec.name, labels.join(","));
        }
        return Ok(());
    }
    let plan = selection.plan()?;
    let images: Vec<_> = planned_images(&plan)
        .into_iter()
        .map(|image| (image, IMAGE_BUILD))
        .collect();
    support::require_images(&images)?;
    let secrets = load_secrets()?;
    let root = support::workspace_root();
    let mut results = Vec::new();
    for (spec, target) in plan {
        let env = environment(target, &secrets);
        let started = Instant::now();
        let mut outcome = Ok(());
        for step in steps(spec.name, target) {
            let mut command = Command::new(step.program);
            command
                .current_dir(&root)
                .args(&step.args)
                .envs(env.iter().map(|(key, value)| (*key, value.as_str())));
            if let Some(directory) = step.target_dir {
                command.env("CARGO_TARGET_DIR", directory);
            }
            outcome = support::run(&mut command);
            if outcome.is_err() {
                break;
            }
        }
        let verdict = if outcome.is_ok() { "PASS" } else { "FAIL" };
        let line = format!(
            "{verdict} {} {} {:.1}s",
            spec.name,
            target.label(),
            started.elapsed().as_secs_f64()
        );
        println!("{line}");
        results.push((line, outcome));
    }
    println!("=== services rounds ===");
    let mut failed = 0;
    for (line, outcome) in &results {
        println!("{line}");
        if let Err(error) = outcome {
            failed += 1;
            eprintln!("  {error:#}");
        }
    }
    if failed > 0 {
        bail!("{failed} of {} rounds failed", results.len());
    }
    Ok(())
}
