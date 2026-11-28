use super::super::affected::{affected, plan, TRIGGERS};
use super::super::rounds::{Selection, Target, ROUNDS};
use super::super::{Kv, Sql};

fn names(paths: &[&str]) -> Vec<&'static str> {
    affected(paths).iter().map(|(spec, _)| spec.name).collect()
}

#[test]
fn affected_is_a_selection_of_its_own_and_excludes_only() {
    let parse = |args: &[&str]| Selection::parse(args.iter().map(|value| (*value).to_owned()));
    assert!(parse(&["--affected", "HEAD"]).is_ok());
    assert!(parse(&["--affected", "HEAD", "--sql", "mysql", "--list"]).is_ok());
    let error = parse(&["--affected", "HEAD", "--only", "session"])
        .unwrap_err()
        .to_string();
    assert!(error.contains("cannot be combined"), "{error}");
}

#[test]
fn every_round_has_trigger_paths_in_round_table_order() {
    let rounds: Vec<_> = ROUNDS.iter().map(|spec| spec.name).collect();
    let triggered: Vec<_> = TRIGGERS.iter().map(|(name, _)| *name).collect();
    assert_eq!(rounds, triggered);
    assert!(TRIGGERS.iter().all(|(_, prefixes)| !prefixes.is_empty()));
}

#[test]
fn a_session_backend_change_selects_both_session_rounds_and_the_stacks_using_it() {
    assert_eq!(
        names(&["plugins/session/src/redis.rs"]),
        [
            "auth",
            "session-sql",
            "session",
            "plugin-stack",
            "redis-cluster"
        ]
    );
    let found = affected(&[
        "plugins/auth/docs/AUTH.md",
        "plugins/session/src/backend.rs",
    ]);
    assert!(found
        .iter()
        .all(|(_, path)| *path == "plugins/session/src/backend.rs"));
}

#[test]
fn markdown_selects_nothing_and_shared_paths_select_every_round() {
    assert!(names(&["plugins/session/README.md", "CHANGELOG.md"]).is_empty());
    assert_eq!(names(&["Cargo.lock"]).len(), ROUNDS.len());
    assert_eq!(names(&["crates/core/src/lib.rs"]).len(), ROUNDS.len());
    assert_eq!(
        names(&["third_party/sqlx-core/src/pool/mod.rs"]),
        [
            "task-sql",
            "task-sql-pause",
            "task-sql-clock",
            "task-sql-blackhole",
            "resident-sql",
            "seaorm",
            "seaorm-replica",
            "auth",
            "auth-sql-pause",
            "auth-sql-blackhole",
            "fly",
            "session-sql",
            "search-db",
            "search-sync",
            "notify",
            "features",
            "settings",
            "plugin-stack",
            "event-durable"
        ]
    );
    assert_eq!(
        names(&[
            "capabilities/event/src/registry/durable.rs",
            "capabilities/event/src/fanout/mod.rs"
        ]),
        ["event-durable"]
    );
}

/// task-kv 里 kxed-smoke 的 `control::redis_` 用例经应用的 `down`、`up` 命令写维护状态。
#[test]
fn the_maintenance_commands_select_the_task_kv_round() {
    assert_eq!(
        names(&["crates/kxed/src/app/cli/builtin/maintenance.rs"]),
        ["resident-sql", "plugin-stack", "task-kv"]
    );
    assert!(!names(&["crates/kxed/src/app/cli/builtin/routes.rs"]).contains(&"task-kv"));
}

#[test]
fn affected_rounds_follow_the_chosen_backends_or_their_first_one() {
    let found = affected(&["capabilities/task/src/storage/redis/mod.rs"]);
    let (default, unselected) = plan(&found, &[]);
    let labels: Vec<_> = default
        .iter()
        .map(|(spec, target)| (spec.name, target.label()))
        .collect();
    assert_eq!(
        labels,
        [
            ("task-sql", "pg"),
            ("task-sql-pause", "pg"),
            ("task-sql-clock", "pg"),
            ("task-sql-blackhole", "pg"),
            ("task-kv", "redis"),
            ("event-durable", "pg")
        ]
    );
    assert!(unselected.is_empty());
    let flagged = [Target::Sql(Sql::Tidb), Target::Kv(Kv::Valkey)];
    let (chosen, unselected) = plan(&found, &flagged);
    let labels: Vec<_> = chosen
        .iter()
        .map(|(spec, target)| (spec.name, target.label()))
        .collect();
    assert_eq!(
        labels,
        [
            ("task-sql", "tidb"),
            ("task-sql-pause", "tidb"),
            ("task-sql-clock", "tidb"),
            ("task-sql-blackhole", "tidb"),
            ("task-kv", "valkey"),
            ("event-durable", "tidb"),
            ("event-durable", "valkey")
        ]
    );
    assert!(unselected.is_empty());
}
