use super::rounds::{run_plan, Selection, Spec, Target, ROUNDS};
use crate::support;
use anyhow::Result;
use std::process::Command;

const SQLX: &str = "third_party/sqlx-core/";
const FRED: &str = "third_party/fred/";
const SEAORM: &str = "plugins/seaorm/";
const TASK: &str = "capabilities/task/";
const SESSION: &str = "plugins/session/";
const REDIS: &str = "plugins/redis/";
const SEARCH: &str = "plugins/search/";
const NOTIFY: &str = "plugins/notify/";
const FEATURES: &str = "plugins/features/";
const SETTINGS: &str = "plugins/settings/";
const ENGINE: &str = "plugins/livecell/engine/src/";
/// 每个轮次都经过这些路径：依赖锁、kxed-core、测试服务定义与轮次命令本身。
const SHARED: &[&str] = &[
    "Cargo.lock",
    "Cargo.toml",
    "crates/core/",
    "crates/macros/",
    "compose.yaml",
    "compose.tools.yaml",
    "tools/xtask/src/services/",
];

/// 改到这些路径前缀时该轮的结论可能变化；Markdown 不改变运行结果，不触发轮次。
pub(super) const TRIGGERS: &[(&str, &[&str])] = &[
    ("task-sql", &[TASK, SQLX]),
    ("task-sql-pause", &[TASK, SQLX]),
    ("task-sql-clock", &[TASK, SQLX]),
    ("task-sql-blackhole", &[TASK, SQLX]),
    (
        "resident-sql",
        &[
            "examples/resident-sql/",
            "capabilities/resident/",
            "crates/kxed/",
            SEAORM,
            SQLX,
        ],
    ),
    ("seaorm", &[SEAORM, SQLX]),
    ("seaorm-replica", &[SEAORM, SQLX, "compose.replica.yaml"]),
    ("auth", &["plugins/auth/", SESSION, SEAORM, SQLX]),
    ("auth-sql-pause", &["plugins/auth/", SEAORM, SQLX]),
    ("auth-sql-blackhole", &["plugins/auth/", SEAORM, SQLX]),
    (
        "fly",
        &[
            "plugins/livecell/fly/",
            "plugins/livecell/sdui/",
            ENGINE,
            SEAORM,
            SQLX,
        ],
    ),
    ("session-sql", &[SESSION, SEAORM, SQLX]),
    ("search-db", &[SEARCH, SEAORM, SQLX]),
    ("search-sync", &[SEARCH, SEAORM, SQLX]),
    ("notify", &[NOTIFY, SEAORM, SQLX]),
    ("features", &[FEATURES, SEAORM, SQLX]),
    ("settings", &[SETTINGS, SEAORM, SQLX]),
    ("session", &[SESSION, REDIS, FRED]),
    ("redis", &[REDIS, FRED]),
    ("security-shared", &["plugins/security/", REDIS, FRED]),
    (
        "plugin-stack",
        &[
            "examples/plugin-stack/",
            "crates/kxed/",
            "plugins/auth/",
            "plugins/authz/",
            "plugins/cache/",
            "plugins/security/",
            SESSION,
            REDIS,
            SEAORM,
            SQLX,
            FRED,
        ],
    ),
    (
        "task-kv",
        &[
            TASK,
            FRED,
            "crates/smoke/",
            "crates/kxed/src/app/cli/builtin/maintenance.rs",
        ],
    ),
    (
        "cache",
        &[
            "plugins/cache/",
            "crates/core/src/crypto/webhook/",
            "crates/kxed/tests/integration/webhook_replay.rs",
            "crates/kxed/tests/cli_exclusive_redis.rs",
            REDIS,
            FRED,
        ],
    ),
    (
        "event-durable",
        &[
            "crates/kxed/src/assembly/durable_event/",
            "crates/kxed/tests/integration/durable_event/",
            "capabilities/event/",
            TASK,
            SQLX,
            FRED,
        ],
    ),
    (
        "upload-s3",
        &["plugins/object-store/", "plugins/livecell/plugin/", ENGINE],
    ),
    ("search-engines", &[SEARCH]),
    (
        "redis-cluster",
        &["plugins/cache/", "plugins/security/", SESSION, REDIS, FRED],
    ),
    (
        "redis-sentinel",
        &["plugins/cache/", "plugins/security/", REDIS, FRED],
    ),
];

/// 按轮次表的顺序返回受这些改动影响的轮次，以及触发它的第一个路径。
pub(super) fn affected<'a>(paths: &[&'a str]) -> Vec<(&'static Spec, &'a str)> {
    ROUNDS
        .iter()
        .filter_map(|spec| {
            let own = TRIGGERS
                .iter()
                .find(|(name, _)| *name == spec.name)
                .map_or(&[][..], |(_, prefixes)| *prefixes);
            paths
                .iter()
                .filter(|path| !path.ends_with(".md"))
                .find(|path| {
                    SHARED
                        .iter()
                        .chain(own)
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
fn changed(rev: &str) -> Result<Vec<String>> {
    let root = support::workspace_root();
    let mut paths = Vec::new();
    for args in [
        vec!["diff", "--name-only", rev],
        vec!["ls-files", "--others", "--exclude-standard"],
    ] {
        let output = support::output(Command::new("git").current_dir(&root).args(args))?;
        let stdout = String::from_utf8_lossy(&output.stdout);
        paths.extend(stdout.lines().map(str::to_owned));
    }
    Ok(paths)
}

pub(super) fn run(selection: &Selection, rev: &str) -> Result<()> {
    let changed = changed(rev)?;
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
        println!("{} {} <- {path}", spec.name, labels.join(","));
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
