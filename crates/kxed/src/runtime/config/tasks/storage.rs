use kxed_core::{ConfigError, ExposeSecret, SecretString};
use kxed_task::storage::SqlTaskStoreConfig;
use std::time::Duration;

#[derive(serde::Deserialize)]
pub(super) struct StorageSection {
    url: SecretString,
    namespace: String,
    max_connections: u32,
    #[serde(with = "humantime_serde")]
    pub startup_timeout: Duration,
    #[serde(with = "humantime_serde")]
    connect_timeout: Duration,
    #[serde(with = "humantime_serde")]
    pub lease_duration: Duration,
    #[serde(default, with = "humantime_serde")]
    poll_interval: Option<Duration>,
}

impl StorageSection {
    /// 未配置时由 `TaskSettings::storage_poll_interval` 按租期推导。
    pub(super) fn poll_interval(&self) -> Option<Duration> {
        self.poll_interval
    }

    pub(super) fn backend(&self) -> Result<TaskStorageBackend, ConfigError> {
        let scheme = self
            .url
            .expose_secret()
            .split_once("://")
            .map(|(scheme, _)| scheme);
        if matches!(scheme, Some("redis" | "rediss" | "valkey" | "valkeys")) {
            #[cfg(feature = "task-redis")]
            {
                return Ok(TaskStorageBackend::Redis(
                    kxed_task::storage::RedisTaskStoreConfig {
                        url: self.url.clone(),
                        namespace: self.namespace.clone(),
                        max_connections: self.max_connections,
                        startup_timeout: self.startup_timeout,
                        connect_timeout: self.connect_timeout,
                        ..Default::default()
                    },
                ));
            }
            #[cfg(not(feature = "task-redis"))]
            return Err(super::config_error(
                "tasks",
                "storage.url requires the task-redis feature",
            ));
        }
        Ok(TaskStorageBackend::Sql(SqlTaskStoreConfig {
            url: self.url.clone(),
            namespace: self.namespace.clone(),
            max_connections: self.max_connections,
            startup_timeout: self.startup_timeout,
            connect_timeout: self.connect_timeout,
            ..Default::default()
        }))
    }

    pub(super) fn validate(&self) -> Result<(), ConfigError> {
        let validation = match self.backend()? {
            TaskStorageBackend::Sql(config) => config.validate(),
            #[cfg(feature = "task-redis")]
            TaskStorageBackend::Redis(config) => config.validate(),
        };
        validation.map_err(|error| {
            let message = match error {
                kxed_task::storage::TaskStoreError::InvalidConfig(rule) => {
                    format!("storage.{rule}")
                }
                error => format!("storage configuration is invalid: {error}"),
            };
            super::config_error("tasks", message)
        })
    }
}

#[derive(Clone)]
pub(crate) enum TaskStorageBackend {
    Sql(SqlTaskStoreConfig),
    #[cfg(feature = "task-redis")]
    Redis(kxed_task::storage::RedisTaskStoreConfig),
}

impl TaskStorageBackend {
    pub(crate) fn configure(self, plugin: kxed_task::TaskPlugin) -> kxed_task::TaskPlugin {
        match self {
            Self::Sql(config) => plugin.with_sql_storage(config),
            #[cfg(feature = "task-redis")]
            Self::Redis(config) => plugin.with_redis_storage(config),
        }
    }

    /// 只给 URL 的 scheme，凭据与主机不出现在命令输出里。
    pub(crate) fn scheme(&self) -> &str {
        let url = match self {
            Self::Sql(config) => config.url.expose_secret(),
            #[cfg(feature = "task-redis")]
            Self::Redis(config) => config.url.expose_secret(),
        };
        url.split_once(':').map_or(url, |(scheme, _)| scheme)
    }
}

pub(super) fn defaults() -> serde_json::Value {
    let sql = SqlTaskStoreConfig::default();
    serde_json::json!({
        "url": sql.url.expose_secret(),
        "namespace": sql.namespace,
        "max_connections": sql.max_connections,
        "startup_timeout": format!("{}s", sql.startup_timeout.as_secs()),
        "connect_timeout": format!("{}s", sql.connect_timeout.as_secs()),
        "lease_duration": "30s",
        "poll_interval": null
    })
}

#[cfg(test)]
mod tests {
    use crate::runtime::RuntimeConfig;
    use kxed_core::ConfigLoader;

    #[test]
    fn redis_storage_requires_its_feature_and_never_falls_back_to_sqlite() {
        for scheme in ["redis", "valkey"] {
            let repository = ConfigLoader::testing()
                .with_override("tasks.storage.url", format!("{scheme}://127.0.0.1:6379/0"))
                .unwrap()
                .load()
                .unwrap();
            let result = RuntimeConfig::from_repository(repository);
            if cfg!(feature = "task-redis") {
                assert!(result.is_ok());
            } else {
                let error = result.err().unwrap().to_string();
                assert!(error.contains("task-redis"));
            }
        }
    }

    #[test]
    fn invalid_storage_connection_does_not_echo_credentials() {
        let repository = ConfigLoader::testing()
            .with_override("tasks.storage.url", "valkey://user:sentinel-password@/0")
            .unwrap()
            .load()
            .unwrap();
        let error = RuntimeConfig::from_repository(repository)
            .err()
            .unwrap()
            .to_string();
        assert!(!error.contains("sentinel-password"));
        assert!(!error.contains("user:"));
    }

    fn storage_error(key: &str, value: impl serde::Serialize) -> Option<String> {
        let repository = ConfigLoader::testing()
            .with_override(key, value)
            .unwrap()
            .load()
            .unwrap();
        RuntimeConfig::from_repository(repository)
            .err()
            .map(|error| error.to_string())
    }

    #[test]
    fn sql_storage_urls_without_their_feature_name_the_facade_feature() {
        for (url, enabled, feature) in [
            (
                "postgres://kxed:sentinel-password@db/kxed",
                cfg!(feature = "task-postgres"),
                "task-postgres",
            ),
            (
                "mysql://kxed:sentinel-password@db/kxed",
                cfg!(feature = "task-mysql"),
                "task-mysql",
            ),
        ] {
            match storage_error("tasks.storage.url", url) {
                None => assert!(enabled, "{url}"),
                Some(error) => {
                    assert!(!enabled, "{error}");
                    assert!(error.contains(feature), "{error}");
                    assert!(!error.contains("sentinel-password"), "{error}");
                }
            }
        }
    }

    #[test]
    fn process_local_acknowledgement_lives_only_under_fabric() {
        let error = storage_error("tasks.storage.allow_process_local_in_cluster", true)
            .expect("the storage section has no acknowledgement key");
        assert!(error.contains("allow_process_local_in_cluster"), "{error}");
        assert!(!error.contains("kxed-tasks.sqlite"), "{error}");

        let error = storage_error("fabric.allow_process_local", ["tasks"])
            .expect("an unknown surface fails closed");
        assert!(error.contains("\"tasks\""), "{error}");
        assert!(error.contains("task_storage"), "{error}");
        assert!(storage_error("fabric.allow_process_local", ["task_storage"]).is_none());
    }

    #[test]
    fn invalid_storage_fields_are_named_by_public_key() {
        let repository = ConfigLoader::testing()
            .with_override("tasks.storage.max_connections", 0)
            .unwrap()
            .load()
            .unwrap();
        let error = RuntimeConfig::from_repository(repository)
            .err()
            .unwrap()
            .to_string();
        assert!(
            error.contains("storage.max_connections must be in 1..=256"),
            "{error}"
        );
    }
}
