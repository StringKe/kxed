use super::super::commands::{steps, TASK_KV_CONTAINER_FAULTS, TASK_KV_TEST};
use super::super::rounds::Target;
use super::super::{Kv, Sql};
use super::rounds::planned;

fn args(name: &str, target: Target) -> Vec<String> {
    let mut steps = steps(name, target);
    steps.pop().expect("round has a test step").args
}

#[test]
fn the_cache_round_runs_the_ignored_lib_cases_with_the_integration_binary() {
    for kv in [Kv::Redis, Kv::Valkey] {
        let first = steps("cache", Target::Kv(kv)).remove(0);
        assert_eq!(first.program, "docker");
        assert!(
            first.args.iter().any(|arg| arg == "task-redis"),
            "{:?}",
            first.args
        );
        let args = args("cache", Target::Kv(kv));
        let flags = args.split(|arg| arg == "--").next().unwrap();
        for target in ["--lib", "--test"] {
            assert!(flags.iter().any(|arg| arg == target), "{target}: {args:?}");
        }
        let harness = &args[flags.len()..];
        assert!(
            harness.iter().any(|arg| arg == "--include-ignored"),
            "{args:?}"
        );
        assert!(!flags.iter().any(|arg| arg == "--all-features"), "{args:?}");
    }
}

/// `Cache::once` 的 Redis 变体在 facade 的 integration binary 里，只能由 cache 轮次跑到。
#[test]
fn the_cache_round_runs_the_redis_webhook_replay_cases() {
    for kv in [Kv::Redis, Kv::Valkey] {
        let steps = steps("cache", Target::Kv(kv));
        let webhook = steps
            .iter()
            .find(|step| {
                step.args
                    .iter()
                    .any(|arg| arg == "test(/^webhook_replay::/)")
            })
            .unwrap_or_else(|| panic!("{steps:?}"));
        for flag in [
            "-p",
            "kxed",
            "--run-ignored",
            "only",
            "--test",
            "integration",
        ] {
            assert!(
                webhook.args.iter().any(|arg| arg == flag),
                "{flag}: {webhook:?}"
            );
        }
    }
}

/// 黑洞用例丢掉专用容器的全部外部 TCP，valkey 目标下其余 `real_server` 用例也连它，必须单独一步。
#[test]
fn the_redis_round_runs_the_blackhole_case_in_a_step_of_its_own() {
    let case = "blackholed_connections_to_a_real_server_are_replaced_and_readiness_recovers";
    for target in [Target::Sql(Sql::Pg), Target::Kv(Kv::Valkey)] {
        let tests: Vec<_> = steps("redis", target)
            .into_iter()
            .filter(|step| step.program == "cargo")
            .map(|step| step.args)
            .collect();
        assert_eq!(tests.len(), 2, "{tests:?}");
        assert!(
            tests[0].ends_with(&["--skip".to_owned(), case.to_owned()]),
            "{tests:?}"
        );
        assert!(
            tests[1].ends_with(&["--exact".to_owned(), case.to_owned()]),
            "{tests:?}"
        );
    }
}

/// 命令单实例的两进程用例是 ignored 的独立 test binary，只能由 cache 轮次跑到。
#[test]
fn the_cache_round_runs_the_two_process_command_exclusion_case() {
    for kv in [Kv::Redis, Kv::Valkey] {
        let steps = steps("cache", Target::Kv(kv));
        let exclusion = steps
            .iter()
            .find(|step| step.args.iter().any(|arg| arg == "cli_exclusive_redis"))
            .unwrap_or_else(|| panic!("{steps:?}"));
        for flag in ["-p", "kxed", "--ignored"] {
            assert!(
                exclusion.args.iter().any(|arg| arg == flag),
                "{flag}: {exclusion:?}"
            );
        }
    }
}

/// 两个服务进程经命令行共用 Redis Task 存储的队列控制用例是 ignored 的，只能由 task-kv 轮次跑到。
#[test]
fn the_task_kv_round_runs_the_two_process_queue_control_cases() {
    for kv in [Kv::Redis, Kv::Valkey] {
        let control = args("task-kv", Target::Kv(kv));
        for flag in ["kxed-smoke", "task-redis", "control::redis_", "--ignored"] {
            assert!(control.iter().any(|arg| arg == flag), "{flag}: {control:?}");
        }
    }
}

/// storage_redis 分两条命令跑：第一条跳过的容器故障模块正是第二条选中的，两条都带完整的套件参数，合起来覆盖整套用例。
#[test]
fn the_task_kv_round_splits_storage_redis_into_two_complementary_batches() {
    for kv in [Kv::Redis, Kv::Valkey] {
        let suites: Vec<_> = steps("task-kv", Target::Kv(kv))
            .into_iter()
            .filter(|step| step.args.iter().any(|arg| arg == "task_storage_redis"))
            .map(|step| step.args)
            .collect();
        assert_eq!(suites.len(), 2, "{suites:?}");
        let base = TASK_KV_TEST.split(' ').collect::<Vec<_>>();
        for suite in &suites {
            assert_eq!(suite[..base.len()], base[..], "{suite:?}");
        }
        let skipped: Vec<_> = suites[0][base.len()..]
            .chunks(2)
            .map(|pair| {
                assert_eq!(pair[0], "--skip", "{pair:?}");
                pair[1].as_str()
            })
            .collect();
        assert_eq!(skipped, TASK_KV_CONTAINER_FAULTS);
        assert_eq!(suites[1][base.len()..], TASK_KV_CONTAINER_FAULTS);
    }
}

/// third_party/README.md 登记的 sqlx-core TLS 补丁回归用例只在 MySQL 上走 TLS，它们必须落在 MySQL 会运行的轮次里。
#[test]
fn the_sqlx_tls_regression_cases_run_in_the_mysql_blackhole_round() {
    let mysql: Vec<_> = planned(&["--sql", "mysql"]).unwrap();
    assert!(
        mysql.contains(&("task-sql-blackhole", "mysql")),
        "{mysql:?}"
    );
    let filter = args("task-sql-blackhole", Target::Sql(Sql::Mysql));
    let filter = filter.last().unwrap();
    let prefix = filter
        .strip_prefix("binary(task_storage_sql) & test(/^")
        .and_then(|rest| rest.strip_suffix("/)"))
        .unwrap_or_else(|| panic!("unexpected blackhole filter {filter}"));
    for case in [
        "faults::blackholed::an_idle_connection_reaped_on_a_blackholed_server_frees_the_pool_slot",
        "faults::blackholed::closing_a_pool_whose_idle_connection_is_blackholed_completes",
    ] {
        assert!(case.starts_with(prefix), "{case} is outside {filter}");
    }
    let task_sql = args("task-sql", Target::Sql(Sql::Mysql));
    let task_sql = task_sql.last().unwrap();
    assert!(
        task_sql.contains("& !test(/^faults::blackholed::/)"),
        "{task_sql}"
    );
}
