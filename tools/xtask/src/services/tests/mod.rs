use super::*;

const ENV: &str = "# comment\nKXED_SERVICES_REGISTRY=docker.io\nKXED_SERVICES_PG_PASSWORD=pgsecret\nKXED_SERVICES_MYSQL_ROOT_PASSWORD=mysecret\nKXED_SERVICES_REDIS_PASSWORD=kvsecret\n\nKXED_SERVICES_MEILI_MASTER_KEY=meilikey\nKXED_SERVICES_TYPESENSE_API_KEY=tskey\nKXED_SERVICES_CLICKHOUSE_PASSWORD=chsecret\n";

fn round(args: &[&str]) -> Round {
    Round::parse(args.iter().map(|value| (*value).to_owned())).unwrap()
}

fn lookup(round: &Round) -> BTreeMap<&'static str, String> {
    let secrets = Secrets::parse(ENV).unwrap();
    variables(round, &secrets).into_iter().collect()
}

#[test]
fn default_round_targets_postgres_and_the_dedicated_redis() {
    let vars = lookup(&round(&[]));
    assert_eq!(
        vars["KXED_TEST_TASK_DATABASE_URL"],
        "postgres://kxed:pgsecret@127.0.0.1:25432/kxed_task_test"
    );
    assert_eq!(vars["KXED_TEST_TASK_DATABASE_CONTAINER"], "kxed-test-pg");
    assert_eq!(
        vars["KXED_FLY_TEST_DATABASE_URL"],
        vars["KXED_TEST_TASK_DATABASE_URL"]
    );
    assert_eq!(vars["KXED_SEAORM_TEST_DIALECT"], "Postgres");
    assert_eq!(
        vars["KXED_TEST_TASK_REDIS_URL"],
        "redis://:kvsecret@127.0.0.1:25380/0"
    );
    assert_eq!(
        vars["KXED_TEST_TASK_REDIS_CONTAINER"],
        "kxed-task-test-redis"
    );
    assert_eq!(
        vars["KXED_TEST_SESSION_REDIS_URL"],
        "redis://:kvsecret@127.0.0.1:25379/0"
    );
    assert!(!vars.contains_key("KXED_TASK_BENCH_DATABASE_URL"));
}

#[test]
fn mysql_and_valkey_round_uses_separate_databases_and_the_valkey_container() {
    let vars = lookup(&round(&["--sql", "mysql", "--kv", "valkey"]));
    assert_eq!(
        vars["KXED_TEST_SEARCH_DATABASE_URL"],
        "mysql://root:mysecret@127.0.0.1:25306/kxed_search_test"
    );
    assert_eq!(vars["KXED_TEST_TASK_DATABASE_CONTAINER"], "kxed-test-mysql");
    assert_eq!(vars["KXED_SEAORM_TEST_DIALECT"], "MySql");
    assert_eq!(
        vars["KXED_TEST_TASK_REDIS_URL"],
        "valkey://:kvsecret@127.0.0.1:25381/0"
    );
    assert_eq!(
        vars["KXED_TEST_TASK_REDIS_CONTAINER"],
        "kxed-task-test-valkey"
    );
}

#[test]
fn tidb_round_has_no_pausable_container() {
    let vars = lookup(&round(&["--sql", "tidb"]));
    assert_eq!(
        vars["KXED_AUTH_TEST_DATABASE_URL"],
        "mysql://root@127.0.0.1:25400/kxed_auth_test"
    );
    assert_eq!(vars["KXED_SEAORM_TEST_DIALECT"], "TiDb");
    assert!(!vars.contains_key("KXED_TEST_TASK_DATABASE_CONTAINER"));
}

#[test]
fn bench_backend_selects_the_task_bench_url() {
    let cases = [
        ("pg", "postgres://kxed:pgsecret@127.0.0.1:25432/kxed_bench"),
        ("mysql", "mysql://root:mysecret@127.0.0.1:25306/kxed_bench"),
        ("redis", "redis://:kvsecret@127.0.0.1:25379/0"),
        ("valkey", "valkey://:kvsecret@127.0.0.1:25381/0"),
    ];
    for (backend, expected) in cases {
        let vars = lookup(&round(&["--bench", backend]));
        assert_eq!(vars["KXED_TASK_BENCH_DATABASE_URL"], expected, "{backend}");
    }
}

#[test]
fn invalid_arguments_are_rejected() {
    for args in [
        &["--sql", "sqlite"][..],
        &["--kv"][..],
        &["--sql", "pg", "--sql", "mysql"][..],
        &["--cache", "redis"][..],
    ] {
        assert!(Round::parse(args.iter().map(|value| (*value).to_owned())).is_err());
    }
}

fn planned(args: &[&str]) -> anyhow::Result<Vec<(&'static str, &'static str)>> {
    let selection = rounds::Selection::parse(args.iter().map(|value| (*value).to_owned()))?;
    Ok(selection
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
fn a_kv_backend_selects_only_the_task_kv_round() {
    assert_eq!(
        planned(&["--kv", "valkey"]).unwrap(),
        [("task-kv", "valkey")]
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
        assert!(rounds::Selection::parse(args.iter().map(|value| (*value).to_owned())).is_err());
    }
}

#[test]
fn every_round_targets_the_selected_backend_through_its_environment() {
    let secrets = Secrets::parse(ENV).unwrap();
    let selection = rounds::Selection::parse(["--sql", "mysql"].map(str::to_owned)).unwrap();
    for (spec, target) in selection.plan().unwrap() {
        assert!(
            !rounds::steps(spec.name, target).is_empty(),
            "{}",
            spec.name
        );
        let env: BTreeMap<_, _> = rounds::environment(target, &secrets).into_iter().collect();
        assert_eq!(
            env["KXED_TEST_TASK_DATABASE_URL"],
            "mysql://root:mysecret@127.0.0.1:25306/kxed_task_test",
            "{}",
            spec.name
        );
    }
    let selection = rounds::Selection::parse(["--kv", "valkey"].map(str::to_owned)).unwrap();
    let (spec, target) = selection.plan().unwrap().remove(0);
    let env: BTreeMap<_, _> = rounds::environment(target, &secrets).into_iter().collect();
    assert_eq!(
        env["KXED_TEST_TASK_REDIS_URL"],
        "valkey://:kvsecret@127.0.0.1:25381/0"
    );
    assert_eq!(rounds::steps(spec.name, target)[0].program, "docker");
}

#[test]
fn task_sql_rounds_leave_out_cases_of_other_backends() {
    let filter = |sql| match &rounds::steps("task-sql", rounds::Target::Sql(sql))[0].args[..] {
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
    let not_tidb = "statements_outside_transactions_carry_session_wait_limits";
    assert!(tidb.contains(not_tidb) && !pg.contains(not_tidb) && !mysql.contains(not_tidb));
}

#[test]
fn the_redis_plugin_round_reads_the_shared_redis() {
    let vars = lookup(&round(&[]));
    assert_eq!(
        vars["KXED_TEST_REDIS_URL"],
        vars["KXED_TEST_SESSION_REDIS_URL"]
    );
}

#[test]
fn topology_variables_point_at_the_published_cluster_and_sentinel_ports() {
    let vars = lookup(&round(&[]));
    assert_eq!(
        vars["KXED_TEST_REDIS_CLUSTER_URL"],
        "redis-cluster://:kvsecret@127.0.0.1:25391?node=127.0.0.1:25392&node=127.0.0.1:25393"
    );
    assert_eq!(
        vars["KXED_TEST_REDIS_SENTINEL_URL"],
        "redis-sentinel://:kvsecret@127.0.0.1:25384?node=127.0.0.1:25385&node=127.0.0.1:25386&sentinelServiceName=kxed&sentinelPassword=kvsecret"
    );
    assert_eq!(
        vars["KXED_TEST_REDIS_CLUSTER_CONTAINER_PREFIX"],
        "kxed-test-redis-cluster-"
    );
    assert_eq!(
        vars["KXED_TEST_REDIS_SENTINEL_CONTAINER_PREFIX"],
        "kxed-test-redis-sentinel-"
    );
}

#[test]
fn topology_rounds_rebuild_their_profile_before_running_only_their_cases() {
    for (name, profile, filter, init) in [
        ("redis-cluster", "redis-cluster", "cluster::", true),
        ("redis-sentinel", "redis-sentinel", "sentinel::", false),
    ] {
        assert_eq!(planned(&["--only", name]).unwrap(), [(name, "pg")]);
        let steps = rounds::steps(name, rounds::Target::Sql(Sql::Pg));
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

#[test]
fn missing_or_unsafe_secrets_name_the_key_without_echoing_values() {
    let missing = ENV.replace("KXED_SERVICES_REDIS_PASSWORD=kvsecret\n", "");
    let error = Secrets::parse(&missing).err().unwrap().to_string();
    assert!(error.contains("KXED_SERVICES_REDIS_PASSWORD"), "{error}");
    assert!(!error.contains("pgsecret"), "{error}");
    let unsafe_value = ENV.replace("pgsecret", "pg'secret value");
    let error = Secrets::parse(&unsafe_value).err().unwrap().to_string();
    assert!(error.contains("KXED_SERVICES_PG_PASSWORD"), "{error}");
    assert!(!error.contains("secret value"), "{error}");
}
