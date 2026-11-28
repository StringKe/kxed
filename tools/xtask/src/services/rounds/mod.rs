mod execute;

use super::{affected, Kv, Sql, S3};
use anyhow::{bail, Result};
use std::collections::BTreeSet;

#[cfg(test)]
pub(super) use execute::recorded_plan;
pub(crate) use execute::run_recorded;
pub(super) use execute::{environment, run_plan};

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
