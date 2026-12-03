use super::{config_error, EnabledSection};
use kxed_core::{ConfigError, ConfigSection};
use kxed_runtime::task::TaskSettings;
use std::time::Duration;

mod public_keys;
mod queues;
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
pub(crate) struct TasksConfig {
    execution: EnabledSection,
    scheduling: EnabledSection,
    concurrency: serde_json::Value,
    ready: ItemByteSection,
    scheduled: ScheduledSection,
    results: ResultSection,
    #[serde(with = "kxed_duration")]
    dead_letter_retention: Duration,
    idempotency: IdempotencySection,
    cron: CronSection,
    storage: StorageSection,
    map: MapSection,
    queues: queues::QueuesSection,
    routes: std::collections::BTreeMap<String, String>,
    #[serde(with = "kxed_duration")]
    admission_timeout: Duration,
    /// 未配置时取 1s 与 `storage.lease_duration / 3` 中较小者，只调短租期的部署不必同时改它。
    #[serde(default, with = "kxed_duration")]
    control_timeout: Option<Duration>,
    #[serde(with = "kxed_duration")]
    remote_execute_timeout: Duration,
    #[serde(with = "kxed_duration")]
    slow_threshold: Duration,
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
    #[serde(with = "kxed_duration")]
    horizon: Duration,
}

#[derive(serde::Deserialize)]
struct ResultSection {
    items: usize,
    bytes: usize,
    #[serde(with = "kxed_duration")]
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
    #[serde(with = "kxed_duration")]
    resume_fence: Duration,
    #[serde(with = "kxed_duration")]
    misfire_grace: Duration,
    generation: u64,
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

/// 显式写了与 `database.url` 同一个 SQLite 文件的 `tasks.storage.url`：业务写者与 Task 共用写锁，Task 要让出间隙。
#[cfg(feature = "task-sql")]
fn share_business_file(
    backend: TaskStorageBackend,
    repository: &kxed_core::ConfigRepository,
) -> TaskStorageBackend {
    use kxed_core::{ExposeSecret as _, SecretString};
    let TaskStorageBackend::Sql(config) = backend else {
        return backend;
    };
    let business = repository
        .contains("database.url")
        .ok()
        .filter(|present| *present)
        .and_then(|_| repository.get::<SecretString>("database.url").ok());
    match business {
        Some(url) if config.is_same_sqlite_file(url.expose_secret()) => {
            TaskStorageBackend::Sql(config.with_shared_file())
        }
        _ => TaskStorageBackend::Sql(config),
    }
}

#[cfg(not(feature = "task-sql"))]
fn share_business_file(
    backend: TaskStorageBackend,
    _: &kxed_core::ConfigRepository,
) -> TaskStorageBackend {
    backend
}

impl TasksConfig {
    /// `tasks.storage.url` 没写而 `database.url` 指向 SQL 库时与业务库同库，其余情况取 `tasks.storage.url` 或缺省文件。
    pub(crate) fn storage(
        &self,
        repository: &kxed_core::ConfigRepository,
    ) -> Result<TaskStorageBackend, ConfigError> {
        let namespace = self.storage.effective_namespace(repository)?;
        match storage::business_database(repository)? {
            Some(url) => {
                let backend = match self.storage.backend_at_with_namespace(&url, &namespace)? {
                    #[cfg(feature = "task-sql")]
                    TaskStorageBackend::Sql(config) => {
                        TaskStorageBackend::Business(config.with_shared_file())
                    }
                    backend => backend,
                };
                StorageSection::validate_backend(backend.clone())?;
                Ok(backend)
            }
            None => Ok(share_business_file(
                self.storage.backend_with_namespace(&namespace)?,
                repository,
            )),
        }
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
        settings.concurrency = self.concurrency()?;
        settings.result_items = self.results.items;
        settings.result_bytes = self.results.bytes;
        settings.result_ttl = self.results.ttl;
        settings.dead_letter_retention = self.dead_letter_retention;
        settings.idempotency_items = self.idempotency.items;
        settings.idempotency_key_bytes = self.idempotency.key_bytes;
        settings.cron_schedules = self.cron.schedules;
        settings.cron_occurrences = self.cron.occurrences;
        settings.cron_resume_fence = self.cron.resume_fence;
        settings.cron_misfire_grace = self.cron.misfire_grace;
        settings.cron_generation = self.cron.generation;
        settings.map_child_items = self.map.child_items;
        settings.map_child_payload_bytes = self.map.child_payload_bytes;
        settings.map_child_result_items = self.map.child_result_items;
        settings.map_child_result_bytes = self.map.child_result_bytes;
        settings.map_per_root_children = self.map.per_root_children;
        settings.map_per_root_in_flight = self.map.per_root_in_flight;
        settings.map_per_root_bytes = self.map.per_root_bytes;
        settings.map_total_bytes = self.map.total_bytes;
        settings.map_reorder_window = self.map.reorder_window;
        settings.scheduling_enabled = self.scheduling.enabled;
        settings.admission_timeout = self.admission_timeout;
        settings.control_timeout = self.control_timeout;
        settings.remote_execute_timeout = self.remote_execute_timeout;
        settings.slow_threshold = self.slow_threshold;
        settings.storage_lease_duration = self.storage.lease_duration;
        settings.storage_poll_interval = self.storage.poll_interval();
        settings.storage_startup_timeout = self.storage.startup_timeout;
        queues::apply(&self.queues, &mut settings);
        settings.routes = self.routes.clone();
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
        TasksConfig::NAMESPACE,
        format!("{field} must not exceed {limit}"),
    )
}

kxed_core::config_section!(
    TasksConfig,
    cluster_consistent = ["storage.namespace", "cron.misfire_grace", "routes.*"],
    secret_keys = ["storage.url"]
);

impl ConfigSection for TasksConfig {
    const NAMESPACE: &'static str = "tasks";

    fn defaults() -> serde_json::Value {
        let defaults = TaskSettings::default();
        serde_json::json!({
            "execution": { "enabled": true },
            "scheduling": { "enabled": true },
            "concurrency": defaults.concurrency,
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
            "dead_letter_retention": "7d",
            "idempotency": {
                "items": defaults.idempotency_items,
                "key_bytes": defaults.idempotency_key_bytes
            },
            "cron": {
                "schedules": defaults.cron_schedules,
                "occurrences": defaults.cron_occurrences,
                "resume_fence": "3s",
                "misfire_grace": "1m",
                "generation": defaults.cron_generation
            },
            "map": {
                "child_items": defaults.map_child_items,
                "child_payload_bytes": defaults.map_child_payload_bytes,
                "child_result_items": defaults.map_child_result_items,
                "child_result_bytes": defaults.map_child_result_bytes,
                "per_root_children": defaults.map_per_root_children,
                "per_root_in_flight": defaults.map_per_root_in_flight,
                "per_root_bytes": defaults.map_per_root_bytes,
                "total_bytes": defaults.map_total_bytes,
                "reorder_window": defaults.map_reorder_window
            },
            "admission_timeout": "1s",
            "control_timeout": null,
            "remote_execute_timeout": "5s",
            "slow_threshold": "0s",
            "queues": {},
            "routes": {},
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
            TasksConfig::NAMESPACE,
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
                TasksConfig::NAMESPACE,
                format!("concurrency must be in 1..={MAX_TASK_CONCURRENCY_LIMIT}"),
            )
        })?;
    validate_task_concurrency(parsed)
}

#[cfg(test)]
mod tests;
