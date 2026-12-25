use super::*;
use crate::server::RuntimeConfig;
use kxed_core::ConfigLoader;

fn section(mutate: impl FnOnce(&mut serde_json::Value)) -> TasksConfig {
    let mut value = TasksConfig::defaults();
    mutate(&mut value);
    serde_json::from_value(value).expect("tasks defaults must stay deserializable")
}

fn rejection(section: TasksConfig) -> String {
    match section.validate() {
        Ok(()) => panic!("超过公开上限的配置必须 fail-closed"),
        Err(error) => error.to_string(),
    }
}

/// 这四个常量是 kxed 对 consumer 承诺的配置上限；validate 不强制它们时 consumer 读到的就只是文档里的数字，越界配置照样进入运行期。
#[test]
fn public_task_limits_are_enforced_and_inclusive() {
    assert!(section(|_| {}).validate().is_ok());

    let over_items = rejection(section(|value| {
        value["scheduled"]["items"] = serde_json::json!(MAX_TASK_SCHEDULED_CAPACITY_LIMIT + 1);
    }));
    assert!(over_items.contains("scheduled.items"), "{over_items}");
    assert!(
        section(|value| {
            value["scheduled"]["items"] = serde_json::json!(MAX_TASK_SCHEDULED_CAPACITY_LIMIT);
        })
        .validate()
        .is_ok()
    );

    let over_horizon = rejection(section(|value| {
        value["scheduled"]["horizon"] = serde_json::json!("366d");
    }));
    assert!(over_horizon.contains("scheduled.horizon"), "{over_horizon}");

    let over_admission = rejection(section(|value| {
        value["admission_timeout"] = serde_json::json!("61s");
    }));
    assert!(
        over_admission.contains("admission_timeout"),
        "{over_admission}"
    );

    let over_remote = rejection(section(|value| {
        value["remote_execute_timeout"] = serde_json::json!("25h");
    }));
    assert!(
        over_remote.contains("remote_execute_timeout"),
        "{over_remote}"
    );
}

/// 停摆判定低于 1s 心跳本身就会把正常调度当成停摆；错误必须报公开键而不是内部字段名。
#[test]
fn cron_resume_fence_below_one_second_is_rejected_by_public_key() {
    let under = rejection(section(|value| {
        value["cron"]["resume_fence"] = serde_json::json!("300ms");
    }));
    assert!(under.contains("cron.resume_fence"), "{under}");
    assert!(!under.contains("cron_resume_fence"), "{under}");
    assert!(
        section(|value| {
            value["cron"]["resume_fence"] = serde_json::json!("1s");
        })
        .validate()
        .is_ok()
    );
}

#[test]
fn cron_capacities_accept_1024_and_reject_zero_or_more_by_public_key() {
    for key in ["schedules", "occurrences"] {
        assert!(
            section(|value| value["cron"][key] = serde_json::json!(1_024))
                .validate()
                .is_ok()
        );
        for invalid in [0, 1_025] {
            let rejected = rejection(section(|value| {
                value["cron"][key] = serde_json::json!(invalid)
            }));
            assert!(rejected.contains(&format!("cron.{key}")), "{rejected}");
            assert!(!rejected.contains(&format!("cron_{key}")), "{rejected}");
        }
    }
}

const DAY: Duration = Duration::from_secs(24 * 60 * 60);

/// 死信保留期按默认值、`config/tasks.toml`、`KXED__` 环境变量的顺序覆盖，越界时按公开键 fail-closed 且不回显取值。
#[test]
fn dead_letter_retention_follows_source_precedence_and_fails_closed() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(root.path().join("config")).unwrap();
    std::fs::write(
        root.path().join("config/tasks.toml"),
        "dead_letter_retention = '3d'\n",
    )
    .unwrap();
    std::fs::write(
        root.path().join(".env"),
        "KXED__TASKS__DEAD_LETTER_RETENTION=2d\n",
    )
    .unwrap();
    for (files, dotenv, expected) in [(false, false, 7), (true, false, 3), (true, true, 2)] {
        let repository = ConfigLoader::testing()
            .root(root.path())
            .read_files(files)
            .read_dotenv(dotenv)
            .load()
            .unwrap();
        let settings = RuntimeConfig::from_repository(repository)
            .unwrap()
            .into_parts()
            .task;
        assert_eq!(settings.dead_letter_retention, DAY * expected);
    }
    for invalid in ["30s", "366d"] {
        let repository = ConfigLoader::testing()
            .with_override("tasks.dead_letter_retention", invalid)
            .unwrap()
            .load()
            .unwrap();
        let error = RuntimeConfig::from_repository(repository)
            .err()
            .expect("out-of-range retention fails closed")
            .to_string();
        assert!(
            error.contains("dead_letter_retention must be in 1m..=365d"),
            "{error}"
        );
        assert!(!error.contains(invalid), "{error}");
    }
}

/// 慢 attempt 阈值按默认值、`config/tasks.toml`、`KXED__` 环境变量的顺序覆盖；`0s` 关闭，越界按公开键 fail-closed 且不回显取值。
#[test]
fn slow_threshold_follows_source_precedence_and_fails_closed() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(root.path().join("config")).unwrap();
    std::fs::write(
        root.path().join("config/tasks.toml"),
        "slow_threshold = '30s'\n",
    )
    .unwrap();
    std::fs::write(root.path().join(".env"), "KXED__TASKS__SLOW_THRESHOLD=2m\n").unwrap();
    for (files, dotenv, expected) in [(false, false, 0), (true, false, 30), (true, true, 120)] {
        let repository = ConfigLoader::testing()
            .root(root.path())
            .read_files(files)
            .read_dotenv(dotenv)
            .load()
            .unwrap();
        let settings = RuntimeConfig::from_repository(repository)
            .unwrap()
            .into_parts()
            .task;
        assert_eq!(settings.slow_threshold, Duration::from_secs(expected));
    }
    for invalid in ["500us", "25h"] {
        let rejected = rejection(section(|value| {
            value["slow_threshold"] = serde_json::json!(invalid);
        }));
        assert!(
            rejected.contains("slow_threshold must be 0s or in 1ms..=24h"),
            "{rejected}"
        );
        assert!(!rejected.contains(invalid), "{rejected}");
    }
}

/// 只调短租期时控制期限与轮询间隔的缺省值随租期收窄；显式值仍原样生效并照常校验。
#[test]
fn control_timeout_and_poll_interval_default_to_a_third_of_the_lease() {
    let settings = |overrides: &[(&str, &str)]| {
        let mut loader = ConfigLoader::testing();
        for (key, value) in overrides {
            loader = loader.with_override(key, value).unwrap();
        }
        RuntimeConfig::from_repository(loader.load().unwrap())
            .map(|config| config.into_parts().task)
    };
    let defaults = settings(&[]).unwrap();
    assert_eq!(defaults.control_timeout(), Duration::from_secs(1));
    assert_eq!(defaults.storage_poll_interval(), Duration::from_millis(100));
    let short = settings(&[("tasks.storage.lease_duration", "240ms")]).unwrap();
    assert_eq!(short.control_timeout(), Duration::from_millis(80));
    assert_eq!(short.storage_poll_interval(), Duration::from_millis(80));
    let explicit = settings(&[("tasks.control_timeout", "200ms")]).unwrap();
    assert_eq!(explicit.control_timeout(), Duration::from_millis(200));
    assert!(
        settings(&[
            ("tasks.storage.lease_duration", "3s"),
            ("tasks.control_timeout", "2s")
        ])
        .is_err()
    );
}
