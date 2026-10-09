use super::TasksSection;
use crate::runtime::config::config_error;
use kxed_core::{ConfigError, ConfigSection};
use kxed_task::{TaskSettingRule, TaskSettings, TaskSettingsError};

/// facade 总是带持久存储启动，所以按持久要求校验；错误改用 consumer 写的 `tasks.*` 键，
/// 包括 `App::task_concurrency` 覆盖后的组合。
pub(crate) fn validate_task_settings(settings: &TaskSettings) -> Result<(), ConfigError> {
    settings
        .validate_durable()
        .map_err(|error| config_error(TasksSection::NAMESPACE, describe(error)))
}

fn describe(error: TaskSettingsError) -> String {
    let field = public_key(error.field);
    match error.rule {
        TaskSettingRule::Bound(requirement) => format!("{field} {requirement}"),
        TaskSettingRule::NotAbove(other) => {
            format!("{field} must not exceed {}", public_key(other))
        }
        TaskSettingRule::NotBelow(other) => {
            format!("{field} must be at least {}", public_key(other))
        }
        TaskSettingRule::NotAboveThirdOf(other) => {
            format!("{field} must not exceed one third of {}", public_key(other))
        }
    }
}

fn public_key(field: &'static str) -> &'static str {
    match field {
        "ready_items" => "ready.items",
        "ready_bytes" => "ready.bytes",
        "scheduled_items" => "scheduled.items",
        "scheduled_bytes" => "scheduled.bytes",
        "scheduled_horizon" => "scheduled.horizon",
        "running_concurrency" => "concurrency",
        "default_queue_concurrency" => "queues.default_concurrency",
        "result_items" => "results.items",
        "result_bytes" => "results.bytes",
        "result_ttl" => "results.ttl",
        "dead_letter_retention" => "dead_letter_retention",
        "idempotency_items" => "idempotency.items",
        "idempotency_key_bytes" => "idempotency.key_bytes",
        "cron_schedules" => "cron.schedules",
        "cron_occurrences" => "cron.occurrences",
        "cron_resume_fence" => "cron.resume_fence",
        "cron_misfire_grace" => "cron.misfire_grace",
        "graph_child_items" => "map.child_items",
        "graph_child_payload_bytes" => "map.child_payload_bytes",
        "graph_child_result_items" => "map.child_result_items",
        "graph_child_result_bytes" => "map.child_result_bytes",
        "graph_per_root_children" => "map.per_root_children",
        "graph_per_root_in_flight" => "map.per_root_in_flight",
        "graph_per_root_bytes" => "map.per_root_bytes",
        "graph_total_bytes" => "map.total_bytes",
        "graph_reorder_window" => "map.reorder_window",
        "admission_deadline" => "admission_timeout",
        "control_deadline" => "control_timeout",
        "remote_execute_deadline" => "remote_execute_timeout",
        "storage_lease_duration" => "storage.lease_duration",
        "storage_poll_interval" => "storage.poll_interval",
        "storage_startup_deadline" => "storage.startup_timeout",
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use crate::runtime::RuntimeConfig;
    use kxed_core::ConfigLoader;

    fn rejection(key: &str, value: &str) -> String {
        let repository = ConfigLoader::testing()
            .with_override(key, value)
            .unwrap()
            .load()
            .unwrap();
        match RuntimeConfig::from_repository(repository) {
            Ok(_) => panic!("{key}={value} 必须在读取配置时 fail-closed"),
            Err(error) => error.to_string(),
        }
    }

    /// 持久 lease 要求与容量关系都要在读配置时按公开键报错，而不是等 TaskPlugin build 报内部字段名。
    #[test]
    fn durable_and_relationship_errors_name_public_keys() {
        let control = rejection("tasks.control_timeout", "11s");
        assert!(
            control.contains("control_timeout must not exceed one third of storage.lease_duration"),
            "{control}"
        );

        let in_flight = rejection("tasks.concurrency", "8");
        assert!(
            in_flight.contains("map.per_root_in_flight must not exceed concurrency"),
            "{in_flight}"
        );
        assert!(!in_flight.contains("graph_"), "{in_flight}");

        let queue_default = rejection("tasks.queues.default_concurrency", "0");
        assert!(
            queue_default.contains("tasks: queues.default_concurrency must be in 1..=concurrency"),
            "{queue_default}"
        );
    }
}
