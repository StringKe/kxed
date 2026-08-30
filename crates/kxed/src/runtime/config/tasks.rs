use super::{config_error, EnabledSection};
use crate::{ConfigError, ConfigSection};
use kxed_task::TaskSettings;
use std::time::Duration;

pub const MAX_TASK_CONCURRENCY_LIMIT: usize = 4_096;
pub const MAX_TASK_SCHEDULED_CAPACITY_LIMIT: usize = 4_096;
pub const MAX_TASK_SCHEDULED_HORIZON_LIMIT: Duration = Duration::from_secs(365 * 24 * 60 * 60);
pub const MAX_TASK_ADMISSION_TIMEOUT_LIMIT: Duration = Duration::from_secs(60);

#[derive(serde::Deserialize)]
pub(crate) struct TasksSection {
    execution: EnabledSection,
    scheduling: EnabledSection,
    concurrency: serde_json::Value,
    ready: ItemByteSection,
    scheduled: ScheduledSection,
    results: ResultSection,
    idempotency: IdempotencySection,
    cron: CronCapacitySection,
    map: MapSection,
    #[serde(with = "humantime_serde")]
    admission_timeout: Duration,
    #[serde(with = "humantime_serde")]
    control_timeout: Duration,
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
struct CronCapacitySection {
    schedules: usize,
    occurrences: usize,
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
        let settings = TaskSettings {
            ready_items: self.ready.items,
            ready_bytes: self.ready.bytes,
            scheduled_items: self.scheduled.items,
            scheduled_bytes: self.scheduled.bytes,
            scheduled_horizon: self.scheduled.horizon,
            running_concurrency: self.concurrency()?,
            result_items: self.results.items,
            result_bytes: self.results.bytes,
            result_ttl: self.results.ttl,
            idempotency_items: self.idempotency.items,
            idempotency_key_bytes: self.idempotency.key_bytes,
            cron_schedules: self.cron.schedules,
            cron_occurrences: self.cron.occurrences,
            graph_child_items: self.map.child_items,
            graph_child_payload_bytes: self.map.child_payload_bytes,
            graph_child_result_items: self.map.child_result_items,
            graph_child_result_bytes: self.map.child_result_bytes,
            graph_per_root_children: self.map.per_root_children,
            graph_per_root_in_flight: self.map.per_root_in_flight,
            graph_per_root_bytes: self.map.per_root_bytes,
            graph_total_bytes: self.map.total_bytes,
            graph_reorder_window: self.map.reorder_window,
            admission_deadline: self.admission_timeout,
            control_deadline: self.control_timeout,
        };
        settings
            .validate()
            .map_err(|error| config_error(Self::NAMESPACE, error.to_string()))?;
        Ok(settings)
    }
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
                "occurrences": defaults.cron_occurrences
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
            "control_timeout": "1s"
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
