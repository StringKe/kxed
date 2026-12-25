use super::super::commands::{steps, teardown};
use super::super::rounds::{Target, recorded_plan};
use super::super::{Kv, S3, Sql};
use super::rounds::planned;

#[test]
fn verify_all_appends_the_profile_rounds_on_each_chosen_backend_they_take() {
    let tail = |flagged, count: usize| {
        let plan = recorded_plan(flagged).unwrap();
        let names: Vec<_> = plan
            .iter()
            .map(|(spec, target)| (spec.name, target.label()))
            .collect();
        names[names.len() - count..].to_vec()
    };
    let topology = [("redis-cluster", "pg"), ("redis-sentinel", "pg")];
    for (flagged, engines) in [
        (vec![Target::Sql(Sql::Mysql)], "mysql"),
        (vec![Target::Sql(Sql::Pg), Target::S3(S3::Rustfs)], "pg"),
        (vec![Target::Kv(Kv::Valkey)], "pg"),
    ] {
        let expected = [[("search-engines", engines)].as_slice(), &topology].concat();
        assert_eq!(tail(flagged, 3), expected);
    }
    let every_sql = vec![
        Target::Sql(Sql::Pg),
        Target::Sql(Sql::Mysql),
        Target::Sql(Sql::Tidb),
    ];
    assert_eq!(
        tail(every_sql, 5),
        [
            ("search-engines", "pg"),
            ("search-engines", "mysql"),
            ("search-engines", "tidb"),
            ("redis-cluster", "pg"),
            ("redis-sentinel", "pg"),
        ]
    );
}

#[test]
fn search_engines_runs_only_the_relay_processes_on_a_mysql_protocol_database() {
    let args = |sql| {
        let steps = steps("search-engines", Target::Sql(sql));
        steps.last().unwrap().args.join(" ")
    };
    assert!(args(Sql::Pg).contains("--include-ignored --skip shared_database_contract"));
    for sql in [Sql::Mysql, Sql::Tidb] {
        let args = args(sql);
        assert!(
            args.contains("--test search_integration sync_processes:: --"),
            "{args}"
        );
        assert!(
            args.ends_with("--skip sync_processes::relay_entry"),
            "{args}"
        );
    }
}

#[test]
fn search_engines_starts_every_engine_of_the_search_profile_before_its_cases() {
    for sql in [Sql::Pg, Sql::Mysql, Sql::Tidb] {
        let steps = steps("search-engines", Target::Sql(sql));
        assert_eq!(steps.len(), 2);
        assert_eq!(steps[0].program, "docker");
        assert_eq!(
            steps[0].args.join(" "),
            "compose --profile search up --detach --wait meili typesense clickhouse elasticsearch opensearch"
        );
        assert_eq!(steps[1].program, "cargo");
        assert!(teardown("search-engines", Target::Sql(sql)).is_empty());
    }
}

#[test]
fn topology_rounds_rebuild_their_profile_before_running_only_their_cases() {
    for (name, profile, filter, init, crates) in [
        ("redis-cluster", "redis-cluster", "cluster::", true, 4),
        ("redis-sentinel", "redis-sentinel", "sentinel::", false, 3),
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
        let tests: Vec<_> = steps
            .iter()
            .filter(|step| step.program == "cargo")
            .collect();
        assert_eq!(
            tests.len(),
            crates,
            "{name}: redis, cache, security and, on the cluster, session"
        );
        assert_eq!(steps.last().unwrap().program, "cargo", "{name}");
        for test in tests {
            assert_eq!(test.args.last().map(String::as_str), Some(filter), "{name}");
        }
        let started: Vec<_> = up
            .args
            .iter()
            .skip_while(|arg| *arg != "--renew-anon-volumes")
            .skip(1)
            .collect();
        let stop = teardown(name, Target::Sql(Sql::Pg));
        assert_eq!(stop.len(), 1, "{name}");
        assert_eq!(
            &stop[0].args[..4],
            ["compose", "--profile", profile, "stop"],
            "{name}"
        );
        assert_eq!(
            stop[0].args[4..].iter().collect::<Vec<_>>(),
            started,
            "{name} stops every node it started"
        );
    }
    assert!(
        teardown("task-sql", Target::Sql(Sql::Mysql)).is_empty(),
        "shared services are stopped by verify-all"
    );
}

/// pg 的 task-sql、auth、fly 先重建 `pg-clusters` 的两台集群再跑用例，结束停掉同两台；MySQL 系不碰它们。
#[test]
fn pg_rounds_with_cross_cluster_cases_rebuild_and_stop_the_cluster_pair() {
    for name in ["task-sql", "auth", "fly"] {
        let pg = steps(name, Target::Sql(Sql::Pg));
        let up = pg[0].args.join(" ");
        assert_eq!(pg[0].program, "docker", "{name}");
        assert!(
            up.ends_with("--force-recreate --renew-anon-volumes pg-cluster-a pg-cluster-b"),
            "{name}: {up}"
        );
        let stop = teardown(name, Target::Sql(Sql::Pg));
        assert_eq!(
            stop[0].args.join(" "),
            "compose --profile pg-clusters stop pg-cluster-a pg-cluster-b"
        );
        for sql in [Sql::Mysql, Sql::Tidb] {
            assert!(
                steps(name, Target::Sql(sql))
                    .iter()
                    .all(|step| step.program == "cargo"),
                "{name}"
            );
            assert!(teardown(name, Target::Sql(sql)).is_empty(), "{name}");
        }
    }
}

/// 主从对每轮重建、跑完停掉，只跑读连接用例，`--sql pg` 带上它，MySQL 系没有这一轮。
#[test]
fn the_replica_round_rebuilds_the_pair_and_runs_only_the_read_connection_cases() {
    let pg = Target::Sql(Sql::Pg);
    assert_eq!(
        planned(&["--only", "seaorm-replica"]).unwrap(),
        [("seaorm-replica", "pg")]
    );
    assert!(
        planned(&["--sql", "pg"])
            .unwrap()
            .contains(&("seaorm-replica", "pg"))
    );
    assert!(
        !planned(&["--sql", "mysql"])
            .unwrap()
            .iter()
            .any(|(name, _)| *name == "seaorm-replica")
    );
    let steps = steps("seaorm-replica", pg);
    let started: Vec<_> = steps[0]
        .args
        .iter()
        .skip_while(|arg| *arg != "--renew-anon-volumes")
        .skip(1)
        .collect();
    assert_eq!(started, ["pg-primary", "pg-replica"]);
    let test = steps.last().unwrap();
    for arg in [
        "--features",
        "seaorm-postgres",
        "--test",
        "seaorm_read_replica",
        "--ignored",
    ] {
        assert!(
            test.args.iter().any(|value| value == arg),
            "{arg}: {test:?}"
        );
    }
    let stop = &teardown("seaorm-replica", pg)[0];
    assert_eq!(
        stop.args[4..].iter().collect::<Vec<_>>(),
        started,
        "the round stops the pair it started"
    );
}
