use super::super::commands::{steps, teardown};
use super::super::rounds::Target;
use super::super::Sql;
use super::rounds::planned;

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
        let tests: Vec<_> = steps
            .iter()
            .filter(|step| step.program == "cargo")
            .collect();
        assert_eq!(tests.len(), 3, "{name}: redis, cache and security");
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
