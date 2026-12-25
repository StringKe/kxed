use super::rounds::{ROUNDS, Selection, Spec, Target, run_plan};
use crate::support;
use anyhow::Result;
use std::path::Path;
use std::process::Command;

const SQL: &[&str] = &["third_party/sqlx-core/", "third_party/sea-orm/"];
const SEAORM: &[&str] = &[
    "crates/plugins/src/seaorm/",
    "crates/plugins/tests/seaorm/",
    "third_party/sea-orm-migration/",
];
const TASK: &[&str] = &["crates/runtime/src/task/", "crates/runtime/tests/task/"];
const RESIDENT: &[&str] = &[
    "crates/runtime/src/resident/",
    "crates/runtime/tests/resident/",
];
const EVENT: &[&str] = &["crates/runtime/src/event/", "crates/runtime/tests/event/"];
const SESSION: &[&str] = &[
    "crates/plugins/src/session/",
    "crates/plugins/tests/session/",
];
const REDIS: &[&str] = &[
    "crates/plugins/src/redis/",
    "crates/plugins/tests/redis/",
    "third_party/fred/",
];
const SEARCH: &[&str] = &["crates/plugins/src/search/", "crates/plugins/tests/search/"];
const NOTIFY: &[&str] = &["crates/plugins/src/notify/", "crates/plugins/tests/notify/"];
const FEATURES: &[&str] = &[
    "crates/plugins/src/settings/flags/",
    "crates/plugins/tests/features/",
];
const SETTINGS: &[&str] = &[
    "crates/plugins/src/settings/",
    "crates/plugins/tests/settings/",
];
const AUTH: &[&str] = &["crates/plugins/src/auth/", "crates/plugins/tests/auth/"];
const CACHE: &[&str] = &["crates/plugins/src/cache/", "crates/plugins/tests/cache/"];
const SECURITY: &[&str] = &[
    "crates/plugins/src/security/",
    "crates/plugins/tests/security/",
];
const FLY: &[&str] = &["crates/livecell/", "crates/i18n/"];
const UPLOAD_S3: &[&str] = &[
    "crates/plugins/src/object_store/",
    "crates/plugins/tests/object_store/",
    "third_party/object_store/",
    "crates/plugins/src/livecell/",
    "crates/plugins/tests/livecell/",
    "crates/livecell/src/",
];
const PLUGIN_STACK_EXTRA: &[&str] = &["examples/plugin-stack/", "crates/kxed/"];
const TASK_KV_EXTRA: &[&str] = &[
    "third_party/fred/",
    "crates/smoke/",
    "crates/kxed/src/app/cli/builtin/maintenance.rs",
];
const CACHE_EXTRA: &[&str] = &[
    "crates/core/src/crypto/webhook/",
    "crates/kxed/tests/integration/webhook_replay.rs",
    "crates/kxed/tests/cli_exclusive_redis.rs",
];
const DURABLE_EVENT_EXTRA: &[&str] = &[
    "crates/kxed/src/plugins/domain_events.rs",
    "crates/plugins/src/domain_events/",
    "crates/kxed/tests/durable_event/",
    "third_party/fred/",
];
const RESIDENT_SQL_EXTRA: &[&str] = &["examples/resident-sql/", "crates/kxed/"];
const REPLICA_COMPOSE: &[&str] = &["compose.replica.yaml"];

/// 每个轮次都经过这些路径：依赖锁、基础包、聚合包清单、测试服务定义与轮次命令本身。
pub(super) const SHARED: &[&str] = &[
    "Cargo.lock",
    "Cargo.toml",
    "crates/core/",
    "crates/duration/",
    "crates/macros/",
    "crates/runtime/Cargo.toml",
    "crates/plugins/Cargo.toml",
    "crates/livecell/Cargo.toml",
    "compose.yaml",
    "compose.tools.yaml",
    "tools/xtask/src/services/",
];

/// 改到这些路径前缀时该轮的结论可能变化；Markdown 不改变运行结果，不触发轮次。
pub(super) const TRIGGERS: &[(&str, &[&[&str]])] = &[
    ("task-sql", &[TASK, SQL]),
    ("task-sql-pause", &[TASK, SQL]),
    ("task-sql-clock", &[TASK, SQL]),
    ("task-sql-blackhole", &[TASK, SQL]),
    ("resident-sql", &[RESIDENT_SQL_EXTRA, RESIDENT, SEAORM, SQL]),
    ("seaorm", &[SEAORM, SQL]),
    ("seaorm-replica", &[SEAORM, SQL, REPLICA_COMPOSE]),
    ("auth", &[AUTH, SESSION, SEAORM, SQL]),
    ("auth-sql-pause", &[AUTH, SEAORM, SQL]),
    ("auth-sql-blackhole", &[AUTH, SEAORM, SQL]),
    ("fly", &[FLY, SEAORM, SQL]),
    ("session-sql", &[SESSION, SEAORM, SQL]),
    ("search-db", &[SEARCH, SEAORM, SQL]),
    ("search-sync", &[SEARCH, SEAORM, SQL]),
    ("notify", &[NOTIFY, SEAORM, SQL]),
    ("features", &[FEATURES, SEAORM, SQL]),
    ("settings", &[SETTINGS, SEAORM, SQL]),
    ("session", &[SESSION, REDIS]),
    ("redis", &[REDIS]),
    ("security-shared", &[SECURITY, REDIS]),
    (
        "plugin-stack",
        &[
            PLUGIN_STACK_EXTRA,
            AUTH,
            CACHE,
            SECURITY,
            SESSION,
            REDIS,
            SEAORM,
            SQL,
        ],
    ),
    ("task-kv", &[TASK, TASK_KV_EXTRA]),
    ("cache", &[CACHE, CACHE_EXTRA, REDIS]),
    ("event-durable", &[DURABLE_EVENT_EXTRA, EVENT, TASK, SQL]),
    ("upload-s3", &[UPLOAD_S3]),
    ("search-engines", &[SEARCH]),
    ("redis-cluster", &[CACHE, SECURITY, SESSION, REDIS]),
    ("redis-sentinel", &[CACHE, SECURITY, REDIS]),
];

/// 按轮次表的顺序返回受这些改动影响的轮次，以及触发它的第一个路径。
pub(super) fn affected<'a>(paths: &[&'a str]) -> Vec<(&'static Spec, &'a str)> {
    ROUNDS
        .iter()
        .filter_map(|spec| {
            let own = TRIGGERS
                .iter()
                .find(|(name, _)| *name == spec.name)
                .map_or(&[][..], |(_, groups)| *groups);
            paths
                .iter()
                .filter(|path| !path.ends_with(".md"))
                .find(|path| {
                    SHARED
                        .iter()
                        .chain(own.iter().flat_map(|group| group.iter()))
                        .any(|prefix| path.starts_with(prefix))
                })
                .map(|path| (spec, *path))
        })
        .collect()
}

/// 后端沿用 `--sql`、`--kv`、`--s3`，没给时每轮用第一个后端，与 `--only` 一致；选中的后端都不适用的轮次另行返回。
pub(super) fn plan(
    affected: &[(&'static Spec, &str)],
    flagged: &[Target],
) -> (Vec<(&'static Spec, Target)>, Vec<&'static Spec>) {
    let mut plan = Vec::new();
    let mut unselected = Vec::new();
    for (spec, _) in affected {
        if flagged.is_empty() {
            plan.push((*spec, spec.targets[0]));
            continue;
        }
        let before = plan.len();
        plan.extend(
            spec.targets
                .iter()
                .filter(|target| flagged.contains(target))
                .map(|target| (*spec, *target)),
        );
        if plan.len() == before {
            unselected.push(*spec);
        }
    }
    (plan, unselected)
}

/// 与 `<rev>` 相比改过的路径：已跟踪文件对比工作区（含未提交改动），再加未跟踪文件。
pub(super) fn changed(root: &Path, rev: &str) -> Result<Vec<String>> {
    let mut paths = Vec::new();
    for args in [
        &["diff", "--no-renames", "--name-only", "-z", rev, "--"][..],
        &["ls-files", "--others", "--exclude-standard", "-z"],
    ] {
        let output = support::output(Command::new("git").current_dir(root).args(args))?;
        let stdout = String::from_utf8_lossy(&output.stdout);
        paths.extend(stdout.split_terminator('\0').map(str::to_owned));
    }
    Ok(paths)
}

pub(super) fn run(selection: &Selection, rev: &str) -> Result<()> {
    let changed = changed(&support::workspace_root(), rev)?;
    let paths: Vec<&str> = changed.iter().map(String::as_str).collect();
    let affected = affected(&paths);
    let (plan, unselected) = plan(&affected, &selection.flagged);
    println!("=== rounds affected since {rev} ===");
    for (spec, path) in &affected {
        let labels: Vec<_> = plan
            .iter()
            .filter(|(planned, _)| planned.name == spec.name)
            .map(|(_, target)| target.label())
            .collect();
        println!(
            "{} {} <- {}",
            spec.name,
            labels.join(","),
            path.escape_debug()
        );
    }
    for spec in &unselected {
        let labels: Vec<_> = spec.targets.iter().map(|target| target.label()).collect();
        eprintln!(
            "not selected: {} runs only on {}",
            spec.name,
            labels.join(", ")
        );
    }
    if selection.list || plan.is_empty() {
        return Ok(());
    }
    run_plan(&plan)
}
