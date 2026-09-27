use crate::{ConfigError, ExposeSecret, SecretString};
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
    #[serde(with = "humantime_serde")]
    pub poll_interval: Duration,
}

impl StorageSection {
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
        "poll_interval": "100ms"
    })
}

#[cfg(test)]
mod tests {
    use crate::{ConfigLoader, RuntimeConfig};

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
