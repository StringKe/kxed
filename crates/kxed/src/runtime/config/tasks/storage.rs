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
        self.backend_at(&self.url)
    }

    /// `tasks.storage.url` 没写时 Task 存储与业务库同库，其余字段照常取 `tasks.storage`。
    pub(super) fn backend_at(&self, url: &SecretString) -> Result<TaskStorageBackend, ConfigError> {
        let scheme = url
            .expose_secret()
            .split_once("://")
            .map(|(scheme, _)| scheme);
        if matches!(scheme, Some("redis" | "rediss" | "valkey" | "valkeys")) {
            #[cfg(feature = "task-redis")]
            {
                return Ok(TaskStorageBackend::Redis(
                    kxed_task::storage::RedisTaskStoreConfig {
                        url: url.clone(),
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
            url: url.clone(),
            namespace: self.namespace.clone(),
            max_connections: self.max_connections,
            startup_timeout: self.startup_timeout,
            connect_timeout: self.connect_timeout,
            ..Default::default()
        }))
    }

    pub(super) fn validate(&self) -> Result<(), ConfigError> {
        Self::validate_backend(self.backend()?)
    }

    pub(super) fn validate_backend(backend: TaskStorageBackend) -> Result<(), ConfigError> {
        let validation = match backend {
            TaskStorageBackend::Sql(config) | TaskStorageBackend::Business(config) => {
                config.validate()
            }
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

/// 与 Laravel 的 database 队列走默认连接一样：业务库是 SQL 库时 `.within(&txn)` 不必把同一个 URL 写两遍。
pub(super) fn business_database(
    repository: &kxed_core::ConfigRepository,
) -> Result<Option<SecretString>, ConfigError> {
    let seaorm = cfg!(any(
        feature = "seaorm-sqlite",
        feature = "seaorm-postgres",
        feature = "seaorm-mysql"
    ));
    if !seaorm
        || repository.contains("tasks.storage.url")?
        || !repository.contains("database.url")?
    {
        return Ok(None);
    }
    let url: SecretString = repository.get("database.url")?;
    let sql = ["sqlite:", "postgres:", "postgresql:", "mysql:"]
        .iter()
        .any(|scheme| url.expose_secret().starts_with(scheme));
    // 内存 SQLite 每个连接池各是一个库，与业务库同 URL 也不是同一个库。
    let memory = SqlTaskStoreConfig {
        url: url.clone(),
        ..Default::default()
    }
    .is_default_or_memory();
    Ok((sql && !memory).then_some(url))
}

#[derive(Clone)]
pub(crate) enum TaskStorageBackend {
    Sql(SqlTaskStoreConfig),
    /// 没写 `tasks.storage.url` 时沿用的 SQL 业务库；没有 Task 声明与 durable 订阅者的应用不在业务库里建 Task 表。
    Business(SqlTaskStoreConfig),
    #[cfg(feature = "task-redis")]
    Redis(kxed_task::storage::RedisTaskStoreConfig),
}

impl TaskStorageBackend {
    pub(crate) fn configure(self, plugin: kxed_task::TaskPlugin) -> kxed_task::TaskPlugin {
        match self {
            Self::Sql(config) | Self::Business(config) => plugin.with_sql_storage(config),
            #[cfg(feature = "task-redis")]
            Self::Redis(config) => plugin.with_redis_storage(config),
        }
    }

    /// `tasks.storage.url` 显式指向内存 SQLite：Task 状态与维护状态都只在本进程。
    pub(crate) fn is_memory(&self) -> bool {
        matches!(self, Self::Sql(config) if config.is_memory())
    }

    /// 只给 URL 的 scheme，凭据与主机不出现在命令输出里。
    pub(crate) fn scheme(&self) -> &str {
        let url = match self {
            Self::Sql(config) | Self::Business(config) => config.url.expose_secret(),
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

    /// 显式 `tasks.storage.url` 优先，其次是 SQL 业务库，都没有时才是缺省文件；内存库不算业务库。
    #[cfg(any(
        feature = "seaorm-sqlite",
        feature = "seaorm-postgres",
        feature = "seaorm-mysql"
    ))]
    #[test]
    fn task_storage_follows_the_business_database_unless_it_is_set() {
        use kxed_core::ExposeSecret as _;
        let url_of = |overrides: &[(&str, &str)]| {
            let mut loader = ConfigLoader::testing();
            for (key, value) in overrides {
                loader = loader.with_override(key, *value).unwrap();
            }
            let parts = RuntimeConfig::from_repository(loader.load().unwrap())
                .unwrap()
                .into_parts();
            match parts.task_storage {
                crate::runtime::TaskStorageBackend::Sql(config) => {
                    config.url.expose_secret().to_owned()
                }
                crate::runtime::TaskStorageBackend::Business(config) => {
                    format!("business:{}", config.url.expose_secret())
                }
                #[cfg(feature = "task-redis")]
                crate::runtime::TaskStorageBackend::Redis(_) => panic!("expected SQL storage"),
            }
        };
        let business = ("database.url", "sqlite://shop.sqlite?mode=rwc");
        let explicit = ("tasks.storage.url", "sqlite://tasks.sqlite?mode=rwc");
        assert_eq!(url_of(&[business, explicit]), explicit.1);
        assert_eq!(url_of(&[business]), format!("business:{}", business.1));
        assert_eq!(url_of(&[]), "sqlite://kxed-tasks.sqlite?mode=rwc");
        let memory = ("database.url", "sqlite::memory:");
        assert_eq!(url_of(&[memory]), "sqlite://kxed-tasks.sqlite?mode=rwc");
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
