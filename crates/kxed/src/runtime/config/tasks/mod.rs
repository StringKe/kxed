use super::{config_error, EnabledSection};
use crate::{ConfigError, ConfigSection};
use kxed_task::TaskSettings;
use std::time::Duration;

mod public_keys;
mod storage;
pub(crate) use public_keys::validate_task_settings;
use storage::StorageSection;
pub(crate) use storage::TaskStorageBackend;

pub const MAX_TASK_CONCURRENCY_LIMIT: usize = 4_096;
pub const MAX_TASK_SCHEDULED_CAPACITY_LIMIT: usize = 4_096;
pub const MAX_TASK_SCHEDULED_HORIZON_LIMIT: Duration = Duration::from_secs(365 * 24 * 60 * 60);
pub const MAX_TASK_ADMISSION_TIMEOUT_LIMIT: Duration = Duration::from_secs(60);
pub const MAX_TASK_REMOTE_EXECUTE_TIMEOUT_LIMIT: Duration = Duration::from_secs(24 * 60 * 60);
pub const MIN_TASK_CRON_RESUME_FENCE: Duration = Duration::from_secs(1);

#[derive(serde::Deserialize)]
pub(crate) struct TasksSection {
    execution: EnabledSection,
    scheduling: EnabledSection,
    concurrency: serde_json::Value,
    ready: ItemByteSection,
    scheduled: ScheduledSection,
    results: ResultSection,
    idempotency: IdempotencySection,
    cron: CronSection,
    storage: StorageSection,
    map: MapSection,
    #[serde(with = "humantime_serde")]
    admission_timeout: Duration,
    #[serde(with = "humantime_serde")]
    control_timeout: Duration,
    #[serde(with = "humantime_serde")]
    remote_execute_timeout: Duration,
}

#[derive(serde::Deserialize)]
struct ItemByteSection {
    items: usize,
    bytes: usize,
}

#[derive(serde::Deserialize)]
struct ScheduledSection {
    items: usize,
    bytes: usize,
    #[serde(with = "humantime_serde")]
    horizon: Duration,
}

#[derive(serde::Deserialize)]
struct ResultSection {
    items: usize,
    bytes: usize,
    #[serde(with = "humantime_serde")]
    ttl: Duration,
}

#[derive(serde::Deserialize)]
struct IdempotencySection {
    items: usize,
    key_bytes: usize,
}

#[derive(serde::Deserialize)]
struct CronSection {
    schedules: usize,
    occurrences: usize,
    #[serde(with = "humantime_serde")]
    resume_fence: Duration,
}

#[derive(serde::Deserialize)]
struct MapSection {
    child_items: usize,
    child_payload_bytes: usize,
    child_result_items: usize,
    child_result_bytes: usize,
    per_root_children: usize,
    per_root_in_flight: usize,
    per_root_bytes: usize,
    total_bytes: usize,
    reorder_window: usize,
}

impl TasksSection {
    pub(crate) fn storage(&self) -> Result<TaskStorageBackend, ConfigError> {
        self.storage.backend()
    }

    pub(crate) fn execution_enabled(&self) -> bool {
        self.execution.enabled
    }

    pub(crate) fn scheduling_enabled(&self) -> bool {
        self.scheduling.enabled
    }

    pub(crate) fn concurrency(&self) -> Result<usize, ConfigError> {
        parse_concurrency(&self.concurrency)
    }

    pub(crate) fn settings(&self) -> Result<TaskSettings, ConfigError> {
        self.storage.validate()?;
        // TaskSettings 是 non_exhaustive，跨 crate 只能从 default 出发逐字段覆盖。
        let mut settings = TaskSettings::default();
        settings.ready_items = self.ready.items;
        settings.ready_bytes = self.ready.bytes;
        settings.scheduled_items = self.scheduled.items;
        settings.scheduled_bytes = self.scheduled.bytes;
        settings.scheduled_horizon = self.scheduled.horizon;
        settings.running_concurrency = self.concurrency()?;
        settings.result_items = self.results.items;
        settings.result_bytes = self.results.bytes;
        settings.result_ttl = self.results.ttl;
        settings.idempotency_items = self.idempotency.items;
        settings.idempotency_key_bytes = self.idempotency.key_bytes;
        settings.cron_schedules = self.cron.schedules;
        settings.cron_occurrences = self.cron.occurrences;
        settings.cron_resume_fence = self.cron.resume_fence;
        settings.graph_child_items = self.map.child_items;
        settings.graph_child_payload_bytes = self.map.child_payload_bytes;
        settings.graph_child_result_items = self.map.child_result_items;
        settings.graph_child_result_bytes = self.map.child_result_bytes;
        settings.graph_per_root_children = self.map.per_root_children;
        settings.graph_per_root_in_flight = self.map.per_root_in_flight;
        settings.graph_per_root_bytes = self.map.per_root_bytes;
        settings.graph_total_bytes = self.map.total_bytes;
        settings.graph_reorder_window = self.map.reorder_window;
        settings.scheduling_enabled = self.scheduling.enabled;
        settings.admission_deadline = self.admission_timeout;
        settings.control_deadline = self.control_timeout;
        settings.remote_execute_deadline = self.remote_execute_timeout;
        settings.storage_lease_duration = self.storage.lease_duration;
        settings.storage_poll_interval = self.storage.poll_interval;
        settings.storage_startup_deadline = self.storage.startup_timeout;
        // 公开上限比运行期自洽约束更严，先报它才能给出 kxed 承诺的那个数字。
        self.validate_public_limits()?;
        validate_task_settings(&settings)?;
        Ok(settings)
    }

    /// `TaskSettings::validate` 只保证运行期自洽，`MAX_TASK_*` 与 `MIN_TASK_CRON_RESUME_FENCE`
    /// 这些公开常量才是 kxed 对外承诺的配置边界；不在这里强制，consumer 读到的常量就是空承诺。
    fn validate_public_limits(&self) -> Result<(), ConfigError> {
        if self.scheduled.items > MAX_TASK_SCHEDULED_CAPACITY_LIMIT {
            return Err(limit_error(
                "scheduled.items",
                format!("{MAX_TASK_SCHEDULED_CAPACITY_LIMIT}"),
            ));
        }
        if self.scheduled.horizon > MAX_TASK_SCHEDULED_HORIZON_LIMIT {
            return Err(limit_error("scheduled.horizon", "365d".to_owned()));
        }
        if self.admission_timeout > MAX_TASK_ADMISSION_TIMEOUT_LIMIT {
            return Err(limit_error("admission_timeout", "60s".to_owned()));
        }
        if self.remote_execute_timeout > MAX_TASK_REMOTE_EXECUTE_TIMEOUT_LIMIT {
            return Err(limit_error("remote_execute_timeout", "24h".to_owned()));
        }
        if self.cron.resume_fence < MIN_TASK_CRON_RESUME_FENCE {
            return Err(config_error(
                Self::NAMESPACE,
                "cron.resume_fence must be at least 1s".to_owned(),
            ));
        }
        Ok(())
    }
}

fn limit_error(field: &str, limit: String) -> ConfigError {
    config_error(
        TasksSection::NAMESPACE,
        format!("{field} must not exceed {limit}"),
    )
}

impl ConfigSection for TasksSection {
    const NAMESPACE: &'static str = "tasks";

    fn defaults() -> serde_json::Value {
        let defaults = TaskSettings::default();
        serde_json::json!({
            "execution": { "enabled": true },
            "scheduling": { "enabled": true },
            "concurrency": defaults.running_concurrency,
            "ready": { "items": defaults.ready_items, "bytes": defaults.ready_bytes },
            "scheduled": {
                "items": defaults.scheduled_items,
                "bytes": defaults.scheduled_bytes,
                "horizon": "30d"
            },
            "results": {
                "items": defaults.result_items,
                "bytes": defaults.result_bytes,
                "ttl": "5m"
            },
            "idempotency": {
                "items": defaults.idempotency_items,
                "key_bytes": defaults.idempotency_key_bytes
            },
            "cron": {
                "schedules": defaults.cron_schedules,
                "occurrences": defaults.cron_occurrences,
                "resume_fence": "3s"
            },
            "map": {
                "child_items": defaults.graph_child_items,
                "child_payload_bytes": defaults.graph_child_payload_bytes,
                "child_result_items": defaults.graph_child_result_items,
                "child_result_bytes": defaults.graph_child_result_bytes,
                "per_root_children": defaults.graph_per_root_children,
                "per_root_in_flight": defaults.graph_per_root_in_flight,
                "per_root_bytes": defaults.graph_per_root_bytes,
                "total_bytes": defaults.graph_total_bytes,
                "reorder_window": defaults.graph_reorder_window
            },
            "admission_timeout": "1s",
            "control_timeout": "1s",
            "remote_execute_timeout": "5s",
            "storage": storage::defaults()
        })
    }

    fn validate(&self) -> Result<(), ConfigError> {
        self.settings().map(|_| ())
    }
}

pub(crate) fn validate_task_concurrency(value: usize) -> Result<usize, ConfigError> {
    if value == 0 || value > MAX_TASK_CONCURRENCY_LIMIT {
        Err(config_error(
            TasksSection::NAMESPACE,
            format!("concurrency must be in 1..={MAX_TASK_CONCURRENCY_LIMIT}"),
        ))
    } else {
        Ok(value)
    }
}

fn parse_concurrency(value: &serde_json::Value) -> Result<usize, ConfigError> {
    let parsed = value
        .as_u64()
        .and_then(|value| usize::try_from(value).ok())
        .or_else(|| value.as_str()?.parse().ok())
        .ok_or_else(|| {
            config_error(
                TasksSection::NAMESPACE,
                format!("concurrency must be in 1..={MAX_TASK_CONCURRENCY_LIMIT}"),
            )
        })?;
    validate_task_concurrency(parsed)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn section(mutate: impl FnOnce(&mut serde_json::Value)) -> TasksSection {
        let mut value = TasksSection::defaults();
        mutate(&mut value);
        serde_json::from_value(value).expect("tasks defaults must stay deserializable")
    }

    fn rejection(section: TasksSection) -> String {
        match section.validate() {
            Ok(()) => panic!("超过公开上限的配置必须 fail-closed"),
            Err(error) => error.to_string(),
        }
    }

    /// 这四个常量是 kxed 对 consumer 承诺的配置上限。validate 不强制它们，
    /// consumer 读到的就只是文档里的数字，越界配置照样进入运行期。
    #[test]
    fn public_task_limits_are_enforced_and_inclusive() {
        assert!(section(|_| {}).validate().is_ok());

        let over_items = rejection(section(|value| {
            value["scheduled"]["items"] = serde_json::json!(MAX_TASK_SCHEDULED_CAPACITY_LIMIT + 1);
        }));
        assert!(over_items.contains("scheduled.items"), "{over_items}");
        assert!(section(|value| {
            value["scheduled"]["items"] = serde_json::json!(MAX_TASK_SCHEDULED_CAPACITY_LIMIT);
        })
        .validate()
        .is_ok());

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
        assert!(section(|value| {
            value["cron"]["resume_fence"] = serde_json::json!("1s");
        })
        .validate()
        .is_ok());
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
}
