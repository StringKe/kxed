use super::super::commands::steps;
use super::super::rounds::{environment, planned_images, recorded_plan, Selection, Target};
use super::super::{
    Secrets, Sql, FAKETIME_IMAGE, MYSQL_FAKETIME_IMAGE, NETFILTER_IMAGE, PG_FAKETIME_IMAGE, S3,
};
use super::ENV;
use std::collections::BTreeMap;

fn selection(args: &[&str]) -> anyhow::Result<Selection> {
    Selection::parse(args.iter().map(|value| (*value).to_owned()))
}

pub(super) fn planned(args: &[&str]) -> anyhow::Result<Vec<(&'static str, &'static str)>> {
    Ok(selection(args)?
        .plan()?
        .into_iter()
        .map(|(spec, target)| (spec.name, target.label()))
        .collect())
}

#[test]
fn a_sql_backend_selects_every_round_that_runs_on_it() {
    let tidb = planned(&["--sql", "tidb"]).unwrap();
    let names: Vec<_> = tidb.iter().map(|(name, _)| *name).collect();
    assert_eq!(
        names,
        [
            "task-sql",
            "seaorm",
            "auth",
            "fly",
            "session-sql",
            "search-db",
            "search-sync"
        ]
    );
    assert!(tidb.iter().all(|(_, backend)| *backend == "tidb"));

    let pg: Vec<_> = planned(&["--sql", "pg"])
        .unwrap()
        .into_iter()
        .map(|(name, _)| name)
        .collect();
    for name in [
        "task-sql-pause",
        "task-sql-clock",
        "task-sql-blackhole",
        "session-sql",
        "session",
        "redis",
        "security-shared",
        "plugin-stack",
    ] {
        assert!(pg.contains(&name), "{name} must follow --sql pg: {pg:?}");
    }
    for name in [
        "search-engines",
        "task-kv",
        "upload-s3",
        "redis-cluster",
        "redis-sentinel",
    ] {
        assert!(
            !pg.contains(&name),
            "{name} must not follow --sql pg: {pg:?}"
        );
    }
}

#[test]
fn verify_all_appends_the_profile_rounds_whatever_backends_are_chosen() {
    let tail = |flagged| {
        let plan = recorded_plan(flagged).unwrap();
        let names: Vec<_> = plan
            .iter()
            .map(|(spec, target)| (spec.name, target.label()))
            .collect();
        names[names.len() - 3..].to_vec()
    };
    let profile = [
        ("search-engines", "pg"),
        ("redis-cluster", "pg"),
        ("redis-sentinel", "pg"),
    ];
    assert_eq!(tail(vec![Target::Sql(Sql::Mysql)]), profile);
    assert_eq!(
        tail(vec![Target::Sql(Sql::Pg), Target::S3(S3::Rustfs)]),
        profile
    );
}

#[test]
fn a_kv_backend_selects_the_task_kv_and_cache_rounds() {
    assert_eq!(
        planned(&["--kv", "valkey"]).unwrap(),
        [("task-kv", "valkey"), ("cache", "valkey")]
    );
}

#[test]
fn only_selects_one_round_and_names_the_choices_when_unknown() {
    assert_eq!(
        planned(&["--only", "search-engines"]).unwrap(),
        [("search-engines", "pg")]
    );
    assert_eq!(
        planned(&["--only", "seaorm", "--sql", "tidb"]).unwrap(),
        [("seaorm", "tidb")]
    );
    let error = planned(&["--only", "storage"]).unwrap_err().to_string();
    assert!(error.contains("unknown round storage"), "{error}");
    assert!(error.contains("task-sql-pause"), "{error}");
}

#[test]
fn only_rejects_a_backend_the_round_does_not_run_on() {
    let error = planned(&["--only", "plugin-stack", "--sql", "mysql"])
        .unwrap_err()
        .to_string();
    assert!(error.contains("runs only on pg"), "{error}");
    let error = planned(&["--only", "task-kv", "--sql", "pg"])
        .unwrap_err()
        .to_string();
    assert!(error.contains("runs only on redis, valkey"), "{error}");
}

#[test]
fn rounds_require_a_selection_and_reject_repeated_flags() {
    for args in [
        &[][..],
        &["--sql", "pg", "--sql", "mysql"][..],
        &["--sql", "sqlite"][..],
        &["--bench", "pg"][..],
    ] {
        assert!(selection(args).is_err());
    }
}

#[test]
fn every_round_targets_the_selected_backend_through_its_environment() {
    let secrets = Secrets::parse(ENV).unwrap();
    for (spec, target) in selection(&["--sql", "mysql"]).unwrap().plan().unwrap() {
        assert!(!steps(spec.name, target).is_empty(), "{}", spec.name);
        let env: BTreeMap<_, _> = environment(target, &secrets).into_iter().collect();
        assert_eq!(
            env["KXED_TEST_TASK_DATABASE_URL"],
            "mysql://root:mysecret@127.0.0.1:25306/kxed_task_test",
            "{}",
            spec.name
        );
    }
    let (spec, target) = selection(&["--kv", "valkey"])
        .unwrap()
        .plan()
        .unwrap()
        .remove(0);
    let env: BTreeMap<_, _> = environment(target, &secrets).into_iter().collect();
    assert_eq!(
        env["KXED_TEST_TASK_REDIS_URL"],
        "valkey://:kvsecret@127.0.0.1:25381/0"
    );
    assert_eq!(steps(spec.name, target)[0].program, "docker");
}

#[test]
fn only_rounds_that_start_helper_containers_require_local_images() {
    let plan = |args: &[&str]| selection(args).unwrap().plan().unwrap();
    assert_eq!(
        planned_images(&plan(&["--kv", "redis"])),
        [NETFILTER_IMAGE, FAKETIME_IMAGE]
    );
    assert_eq!(
        planned_images(&plan(&["--sql", "pg", "--kv", "valkey"])),
        [PG_FAKETIME_IMAGE, NETFILTER_IMAGE, FAKETIME_IMAGE]
    );
    assert_eq!(
        planned_images(&plan(&["--sql", "mysql"])),
        [MYSQL_FAKETIME_IMAGE, NETFILTER_IMAGE]
    );
    for args in [
        &["--sql", "tidb"][..],
        &["--s3", "rustfs"],
        &["--only", "redis-cluster"],
        &["--only", "search-engines"],
    ] {
        assert!(planned_images(&plan(args)).is_empty(), "{args:?}");
    }
}

#[test]
fn clock_and_blackhole_rounds_run_only_their_own_cases() {
    let filter = |name, sql| {
        steps(name, Target::Sql(sql))[0]
            .args
            .last()
            .cloned()
            .unwrap()
    };
    assert_eq!(
        filter("task-sql-clock", Sql::Pg),
        "binary(storage_sql) & test(/^server_clock::postgres::/)"
    );
    assert_eq!(
        filter("task-sql-clock", Sql::Mysql),
        "binary(storage_sql) & test(/^server_clock::mysql::/)"
    );
    assert!(filter("task-sql-blackhole", Sql::Mysql).contains("faults::blackhole_release::"));
    let error = planned(&["--only", "task-sql-clock", "--sql", "tidb"])
        .unwrap_err()
        .to_string();
    assert!(error.contains("runs only on pg, mysql"), "{error}");
}

#[test]
fn session_sql_rounds_enable_only_the_driver_of_their_backend() {
    let args = |sql| steps("session-sql", Target::Sql(sql))[0].args.join(" ");
    assert!(args(Sql::Pg).contains("--features storage-postgres --test sql_shared"));
    for sql in [Sql::Mysql, Sql::Tidb] {
        assert!(args(sql).contains("--features storage-mysql --test sql_shared"));
    }
    assert!(!args(Sql::Pg).contains("--all-features"));
    let secrets = Secrets::parse(ENV).unwrap();
    let env: BTreeMap<_, _> = environment(Target::Sql(Sql::Tidb), &secrets)
        .into_iter()
        .collect();
    assert_eq!(
        env["KXED_SESSION_TEST_DATABASE_URL"],
        "mysql://root@127.0.0.1:25400/kxed_task_test"
    );
}

#[test]
fn the_object_store_round_starts_rustfs_creates_the_bucket_and_runs_the_upload_case() {
    assert_eq!(
        planned(&["--s3", "rustfs"]).unwrap(),
        [("upload-s3", "rustfs")]
    );
    let steps = steps("upload-s3", Target::S3(S3::Rustfs));
    assert!(steps[0]
        .args
        .join(" ")
        .contains("--profile storage up --detach --wait rustfs"));
    assert!(steps[1].args.join(" ").contains("rustfs-init"));
    assert!(steps[2]
        .args
        .join(" ")
        .contains("-p kxed-plugin-object-store --test s3"));
    assert!(steps[3]
        .args
        .join(" ")
        .contains("--features upload-object-store --test upload_s3"));
    let secrets = Secrets::parse(&format!("{ENV}KXED_SERVICES_S3_SECRET_KEY=s3secret\n")).unwrap();
    let env: BTreeMap<_, _> = environment(Target::S3(S3::Rustfs), &secrets)
        .into_iter()
        .collect();
    assert_eq!(env["KXED_TEST_S3_ENDPOINT"], "http://127.0.0.1:25900");
    assert_eq!(env["KXED_TEST_S3_SECRET_ACCESS_KEY"], "s3secret");
    let sql: BTreeMap<_, _> = environment(Target::Sql(Sql::Pg), &secrets)
        .into_iter()
        .collect();
    assert!(!sql.contains_key("KXED_TEST_S3_ENDPOINT"));
    assert!(Secrets::parse(ENV).unwrap().require_s3().is_err());
}

#[test]
fn task_sql_rounds_leave_out_cases_of_other_backends() {
    let filter = |sql| match &steps("task-sql", Target::Sql(sql))[0].args[..] {
        [.., flag, filter] if flag == "-E" => filter.clone(),
        args => panic!("task-sql has no filter: {args:?}"),
    };
    let (pg, mysql, tidb) = (filter(Sql::Pg), filter(Sql::Mysql), filter(Sql::Tidb));
    for filter in [&pg, &mysql, &tidb] {
        assert!(filter.contains("& !(test(/::sqlite_/)"), "{filter}");
    }
    let mysql_only = "connection::mysql_connections_from_connect";
    let pg_only = [
        "concurrent_index::",
        "released_connection_never_carries",
        "activation::owned_and_injected",
    ];
    assert!(pg.contains(mysql_only) && !mysql.contains(mysql_only) && !tidb.contains(mysql_only));
    for case in pg_only {
        assert!(
            !pg.contains(case) && mysql.contains(case) && tidb.contains(case),
            "{case}"
        );
    }
    for not_grouped in [
        "an_admission_abandoned_inside_its_transaction_returns_the_admission_permit",
        "an_abandoned_finish_frees_its_connection_after_one_continuation_and_one_release_probe",
    ] {
        assert!(
            mysql.contains(not_grouped) && !pg.contains(not_grouped) && !tidb.contains(not_grouped),
            "{not_grouped}"
        );
    }
    let not_tidb = "statements_outside_transactions_carry_session_wait_limits";
    assert!(
        tidb.contains(not_tidb) && !pg.contains(not_tidb) && !mysql.contains(not_tidb),
        "{not_tidb}"
    );
    for own_round in [
        "!test(/^server_clock::/)",
        "!test(/^faults::blackhole_release::/)",
    ] {
        for filter in [&pg, &mysql, &tidb] {
            assert!(filter.contains(own_round), "{own_round}: {filter}");
        }
    }
}

#[test]
fn topology_rounds_rebuild_their_profile_before_running_only_their_cases() {
    for (name, profile, filter, init) in [
        ("redis-cluster", "redis-cluster", "cluster::", true),
        ("redis-sentinel", "redis-sentinel", "sentinel::", false),
    ] {
        assert_eq!(planned(&["--only", name]).unwrap(), [(name, "pg")]);
        let steps = steps(name, Target::Sql(Sql::Pg));
        let up = &steps[0];
        assert_eq!(up.program, "docker");
        for arg in [
            "--profile",
            profile,
            "--force-recreate",
            "--renew-anon-volumes",
        ] {
            assert!(
                up.args.iter().any(|value| value == arg),
                "{name}: {:?}",
                up.args
            );
        }
        let has_init = steps
            .iter()
            .any(|step| step.args.iter().any(|arg| arg == "redis-cluster-init"));
        assert_eq!(has_init, init, "{name}");
        let test = steps.last().unwrap();
        assert_eq!(test.program, "cargo");
        assert_eq!(test.args.last().map(String::as_str), Some(filter), "{name}");
        assert_eq!(test.target_dir, Some("target/all-features"), "{name}");
    }
}
