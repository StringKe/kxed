use super::{load_secrets, variables, Kv, Round, Secrets, Sql};
use crate::support;
use anyhow::{bail, Result};
use std::collections::BTreeSet;
use std::process::Command;
use std::time::Instant;

pub(super) const USAGE: &str =
    "services rounds [--sql pg|mysql|tidb] [--kv redis|valkey] [--only <round>] [--list]";
const ALL_FEATURES: &str = "target/all-features";
/// 冻结用例会 `docker pause` 数据库容器，单独成轮串行运行；lib 里只有这几组用例读真实库变量。
const TASK_SQL_FILTER: &str = "(binary(storage_sql) & !test(/pause_consistency/)) | (kind(lib) & test(/^storage::sql::transaction::(tests|cancel_tests|settlement_tests|admission_tests)::/))";
/// 只适用于部分后端的用例在其他后端上 panic，各轮按后端把它们排除，不靠打印 SKIP 计为通过。
const SQLITE_ONLY: &str = "test(/::sqlite_/)";
const PG_ONLY: &str = "test(/^concurrent_index::/) | test(=storage::sql::transaction::tests::released_connection_never_carries_an_uncounted_transaction) | test(=activation::owned_and_injected_stores_start_when_the_health_scan_outlasts_the_control_deadline)";
const MYSQL_PROTOCOL_ONLY: &str = "test(=connection::mysql_connections_from_connect_keep_the_lock_wait_limit_without_per_transaction_setup)";
const NOT_TIDB: &str = "test(=storage::sql::transaction::tests::statements_outside_transactions_carry_session_wait_limits)";
const SQL: &[Target] = &[
    Target::Sql(Sql::Pg),
    Target::Sql(Sql::Mysql),
    Target::Sql(Sql::Tidb),
];
const PG_MYSQL: &[Target] = &[Target::Sql(Sql::Pg), Target::Sql(Sql::Mysql)];
const PG: &[Target] = &[Target::Sql(Sql::Pg)];
const KV: &[Target] = &[Target::Kv(Kv::Redis), Target::Kv(Kv::Valkey)];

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
    spec("search-engines", PG, false),
    spec("redis-cluster", PG, false),
    spec("redis-sentinel", PG, false),
];
const REDIS_CLUSTER_NODES: &str = "redis-cluster-net redis-cluster-1 redis-cluster-2 redis-cluster-3 redis-cluster-4 redis-cluster-5 redis-cluster-6";
const REDIS_SENTINEL_NODES: &str = "redis-sentinel-net redis-sentinel-master redis-sentinel-replica redis-sentinel-1 redis-sentinel-2 redis-sentinel-3";
const REDIS_TOPOLOGY_TEST: &str = "test --locked -p kxed-plugin-redis --all-features --test topology -- --ignored --test-threads=1 --nocapture";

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

#[derive(Debug, PartialEq)]
pub(super) struct Step {
    pub(super) program: &'static str,
    pub(super) args: Vec<String>,
    pub(super) target_dir: Option<&'static str>,
}

fn step(program: &'static str, args: &str, target_dir: Option<&'static str>) -> Step {
    Step {
        program,
        args: args.split(' ').map(str::to_owned).collect(),
        target_dir,
    }
}

fn cargo(args: &str, target_dir: Option<&'static str>) -> Step {
    step("cargo", args, target_dir)
}

/// 命令与各 crate README、`CONTRIBUTING.md` 的轮次说明一致；ignored 用例只在这里被跑到。
pub(super) fn steps(name: &str, target: Target) -> Vec<Step> {
    let all = Some(ALL_FEATURES);
    match (name, target) {
        ("task-sql", Target::Sql(sql)) => {
            let mut step = cargo("nextest run --profile sql --locked -p kxed-task --all-features --run-ignored all --lib --test storage_sql -E", all);
            step.args.push(task_sql_filter(sql));
            vec![step]
        }
        ("task-sql-pause", _) => vec![cargo("test --locked -p kxed-task --all-features --test storage_sql pause_consistency -- --include-ignored", all)],
        // 套件会 SIGKILL、pause 和重启容器，每轮重建拿到干净的专用实例。
        ("task-kv", _) => vec![
            step("docker", "compose --profile task up --detach --wait --force-recreate --renew-anon-volumes task-redis task-valkey", None),
            cargo("test --locked -p kxed-task --features storage-redis --test storage_redis -- --include-ignored --test-threads=1", None),
        ],
        ("seaorm", Target::Sql(sql)) => {
            // postgres 是默认 feature，MySQL 系轮次要关掉它，否则 PostgreSQL 专属用例会拿 MySQL URL 运行。
            let features = if sql == Sql::Pg { "--features postgres" } else { "--no-default-features --features mysql" };
            vec![cargo(&format!("test --locked -p kxed-plugin-seaorm {features} --lib --test audit -- --ignored"), None)]
        }
        ("auth", _) => vec![cargo("test --locked -p kxed-plugin-auth --all-features --lib -- --ignored", all)],
        ("fly", _) => vec![cargo("test --locked -p kxed-livecell-fly --all-features --lib seaorm::tests:: -- --ignored", all)],
        ("search-db", Target::Sql(sql)) => {
            let mut steps = vec![cargo("test --locked -p kxed-plugin-search --test search shared_database_contract -- --ignored", None)];
            let fts = match sql {
                Sql::Pg => None,
                Sql::Mysql => Some("full_text_hits_rank_and_bind_through_fts_match_word"),
                Sql::Tidb => Some("tidb_without_full_text_falls_back_to_like"),
            };
            if let Some(test) = fts {
                steps.push(cargo(&format!("test --locked -p kxed-plugin-search --all-features --lib database::tidb_fts::tests::{test} -- --ignored --exact"), all));
            }
            steps
        }
        ("search-sync", _) => vec![cargo("test --locked -p kxed-plugin-search --test search shared_database_sync -- --ignored", None)],
        ("session", _) => vec![cargo("test --locked -p kxed-plugin-session --features redis -- --ignored", None)],
        ("redis", _) => vec![cargo("test --locked -p kxed-plugin-redis --all-features --test real_server -- --ignored", all)],
        ("security-shared", _) => vec![cargo("test --locked -p kxed-plugin-security --features redis --lib shared -- --ignored", None)],
        ("plugin-stack", _) => vec![cargo("test --locked -p kxed-example-plugin-stack --test integration notes_schema -- --include-ignored", None)],
        // 故障转移用例会 kill 节点，每轮重建拿到干净的拓扑；cluster 的 nodes.conf 在匿名卷里，必须随之丢弃。
        ("redis-cluster", _) => vec![
            step("docker", &format!("compose --profile redis-cluster up --detach --wait --force-recreate --renew-anon-volumes {REDIS_CLUSTER_NODES}"), None),
            step("docker", "compose --profile redis-cluster run --rm redis-cluster-init", None),
            cargo(&format!("{REDIS_TOPOLOGY_TEST} cluster::"), all),
        ],
        ("redis-sentinel", _) => vec![
            step("docker", &format!("compose --profile redis-sentinel up --detach --wait --force-recreate --renew-anon-volumes {REDIS_SENTINEL_NODES}"), None),
            cargo(&format!("{REDIS_TOPOLOGY_TEST} sentinel::"), all),
        ],
        ("search-engines", _) => vec![cargo("test --locked -p kxed-plugin-search --features elasticsearch,opensearch,clickhouse,meilisearch,typesense --test search -- --include-ignored --skip shared_database_contract --skip shared_database_sync", None)],
        (other, target) => unreachable!("round {other} has no command for {}", target.label()),
    }
}

pub(super) fn task_sql_filter(sql: Sql) -> String {
    let excluded = match sql {
        Sql::Pg => [SQLITE_ONLY, MYSQL_PROTOCOL_ONLY].join(" | "),
        Sql::Mysql => [SQLITE_ONLY, PG_ONLY].join(" | "),
        Sql::Tidb => [SQLITE_ONLY, PG_ONLY, NOT_TIDB].join(" | "),
    };
    format!("({TASK_SQL_FILTER}) & !({excluded})")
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
