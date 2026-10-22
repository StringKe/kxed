use super::super::commands::{steps, teardown};
use super::super::rounds::Target;
use super::super::Sql;
use super::rounds::planned;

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
        teardown("task-sql", Target::Sql(Sql::Pg)).is_empty(),
        "shared services are stopped by verify-all"
    );
}

/// 主从对每轮重建、跑完停掉，只跑读连接用例，`--sql pg` 带上它，MySQL 系没有这一轮。
#[test]
fn the_replica_round_rebuilds_the_pair_and_runs_only_the_read_connection_cases() {
    let pg = Target::Sql(Sql::Pg);
    assert_eq!(
        planned(&["--only", "seaorm-replica"]).unwrap(),
        [("seaorm-replica", "pg")]
    );
    assert!(planned(&["--sql", "pg"])
        .unwrap()
        .contains(&("seaorm-replica", "pg")));
    assert!(!planned(&["--sql", "mysql"])
        .unwrap()
        .iter()
        .any(|(name, _)| *name == "seaorm-replica"));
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
        "postgres",
        "--test",
        "read_replica",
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
