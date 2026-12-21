use kxed_core::{ConfigError, ExposeSecret, SecretString};
#[cfg(feature = "task-sql")]
use kxed_runtime::task::storage::SqlTaskStoreConfig;
use std::time::Duration;

mod resolve;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum StorageBackendKind {
    Memory,
    #[serde(alias = "database")]
    Sql,
    #[serde(alias = "valkey")]
    Redis,
}

#[derive(serde::Deserialize)]
pub(super) struct StorageSection {
    /// 显式指定后端种类：`redis`（别名 `valkey`）在未写 `url` 时自动复用 `redis.url`；`sql`（别名 `database`）与 `memory` 亦可显式指定。
    #[serde(default)]
    backend: Option<StorageBackendKind>,
    /// 只在 `task-sqlite` 编入时有缺省值（工作目录下的 SQLite 文件）；没有 URL 时 Task 在进程内存里运行。
    url: Option<SecretString>,
    namespace: String,
    /// SQL Task 存储表名前缀（如 `"acme"` -> `acme_task_records` 等 6 张表）；未配置时使用默认前缀 `kxed`。
    #[serde(default)]
    table_prefix: Option<String>,
    max_connections: u32,
    #[serde(with = "kxed_duration")]
    pub startup_timeout: Duration,
    #[serde(with = "kxed_duration")]
    connect_timeout: Duration,
    #[serde(with = "kxed_duration")]
    pub lease_duration: Duration,
    #[serde(default, with = "kxed_duration")]
    poll_interval: Option<Duration>,
}

/// 轻量提取 RFC 3986 scheme 前缀，避免密码含未转义 `%` 等字符导致整条 URL 解析失败并误落 SQL 路由。
pub(super) fn extract_scheme(raw: &str) -> Option<String> {
    let (scheme, _) = raw.trim().split_once(':')?;
    let mut bytes = scheme.bytes();
    let first = bytes.next()?;
    if !first.is_ascii_alphabetic()
        || !bytes.all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'))
    {
        return None;
    }
    Some(scheme.to_ascii_lowercase())
}

fn url_scheme(url: &SecretString) -> Option<String> {
    extract_scheme(url.expose_secret())
}

fn is_redis_scheme(scheme: Option<&str>) -> bool {
    matches!(
        scheme,
        Some(
            "redis"
                | "rediss"
                | "valkey"
                | "valkeys"
                | "redis-cluster"
                | "rediss-cluster"
                | "valkey-cluster"
                | "valkeys-cluster"
                | "redis-sentinel"
                | "rediss-sentinel"
                | "valkey-sentinel"
                | "valkeys-sentinel"
                | "redis+unix"
                | "valkey+unix"
        )
    )
}

impl StorageSection {
    /// 未配置时由 `TaskSettings::storage_poll_interval` 按租期推导。
    pub(super) fn poll_interval(&self) -> Option<Duration> {
        self.poll_interval
    }

    pub(super) fn backend_with_namespace(
        &self,
        namespace: &str,
    ) -> Result<TaskStorageBackend, ConfigError> {
        match &self.url {
            Some(url) => self.backend_at_with_namespace(url, namespace),
            None => Ok(TaskStorageBackend::Memory),
        }
    }

    pub(super) fn backend(&self) -> Result<TaskStorageBackend, ConfigError> {
        self.backend_with_namespace(&self.namespace)
    }

    /// `tasks.storage.url` 没写时 Task 存储与业务库同库，其余字段照常取 `tasks.storage`。
    pub(super) fn backend_at_with_namespace(
        &self,
        url: &SecretString,
        namespace: &str,
    ) -> Result<TaskStorageBackend, ConfigError> {
        #[cfg(not(any(feature = "task-redis", feature = "task-sql")))]
        let _ = namespace;
        let scheme = url_scheme(url);
        if is_redis_scheme(scheme.as_deref()) {
            #[cfg(feature = "task-redis")]
            {
                return Ok(TaskStorageBackend::Redis(
                    kxed_runtime::task::storage::RedisTaskStoreConfig::default()
                        .with_url(url.clone())
                        .with_namespace(namespace.to_owned())
                        .with_max_connections(self.max_connections)
                        .with_startup_timeout(self.startup_timeout)
                        .with_connect_timeout(self.connect_timeout),
                ));
            }
            #[cfg(not(feature = "task-redis"))]
            return Err(super::config_error(
                "tasks",
                "storage.url requires the task-redis feature",
            ));
        }
        #[cfg(feature = "task-sql")]
        {
            let mut config = SqlTaskStoreConfig::default()
                .with_url(url.clone())
                .with_namespace(namespace.to_owned())
                .with_max_connections(self.max_connections)
                .with_startup_timeout(self.startup_timeout)
                .with_connect_timeout(self.connect_timeout);
            if let Some(prefix) = &self.table_prefix {
                config = config.with_table_prefix(prefix).map_err(storage_error)?;
            }
            Ok(TaskStorageBackend::Sql(config))
        }
        #[cfg(not(feature = "task-sql"))]
        Err(super::config_error(
            "tasks",
            match scheme.as_deref() {
                Some("sqlite") => "storage.url requires the task-sqlite feature".to_owned(),
                Some("postgres" | "postgresql") => {
                    "storage.url requires the task-postgres feature".to_owned()
                }
                Some("mysql") => "storage.url requires the task-mysql feature".to_owned(),
                _ => "storage.url scheme is not supported".to_owned(),
            },
        ))
    }

    pub(super) fn effective_namespace(
        &self,
        repository: &kxed_core::ConfigRepository,
    ) -> Result<String, ConfigError> {
        if repository.contains("tasks.storage.namespace")? {
            return Ok(self.namespace.clone());
        }
        let app = repository.config::<kxed_core::crypto::AppConfig>()?;
        Ok(app.namespace(&self.namespace))
    }

    pub(super) fn validate(&self) -> Result<(), ConfigError> {
        kxed_runtime::task::storage::validate_connection_fields(
            &self.namespace,
            self.max_connections,
            self.startup_timeout,
            self.connect_timeout,
        )
        .map_err(storage_error)?;
        if let Some(prefix) = &self.table_prefix {
            validate_table_prefix(prefix)?;
        }
        match self.backend {
            Some(StorageBackendKind::Memory) => Ok(()),
            Some(StorageBackendKind::Sql) => {
                #[cfg(not(feature = "task-sql"))]
                return Err(super::config_error(
                    "tasks",
                    "storage.backend = \"sql\" requires the task-sql feature",
                ));
                #[cfg(feature = "task-sql")]
                Ok(())
            }
            Some(StorageBackendKind::Redis) => {
                #[cfg(not(feature = "task-redis"))]
                return Err(super::config_error(
                    "tasks",
                    "storage.backend = \"redis\" requires the task-redis feature",
                ));
                #[cfg(feature = "task-redis")]
                Ok(())
            }
            None => Self::validate_backend(self.backend()?),
        }
    }

    pub(super) fn validate_backend(backend: TaskStorageBackend) -> Result<(), ConfigError> {
        match backend {
            TaskStorageBackend::Memory => Ok(()),
            #[cfg(feature = "task-sql")]
            TaskStorageBackend::Sql(config) | TaskStorageBackend::Business(config) => {
                config.validate().map_err(storage_error)
            }
            #[cfg(feature = "task-redis")]
            TaskStorageBackend::Redis(config) => config.validate().map_err(storage_error),
        }
    }
}

fn storage_error(error: kxed_runtime::task::storage::TaskStoreError) -> ConfigError {
    let message = match error {
        kxed_runtime::task::storage::TaskStoreError::InvalidConfig(rule) => {
            format!("storage.{rule}")
        }
        error => format!("storage configuration is invalid: {error}"),
    };
    super::config_error("tasks", message)
}

#[derive(Clone)]
pub(crate) enum TaskStorageBackend {
    /// 没有 `tasks.storage.url`，也没有 `task-sqlite` 提供的缺省文件：Task 在进程内存里运行，重启即丢。
    Memory,
    #[cfg(feature = "task-sql")]
    Sql(SqlTaskStoreConfig),
    /// 没写 `tasks.storage.url` 时沿用的 SQL 业务库；没有 Task 声明与 durable 订阅者的应用不在业务库里建 Task 表。
    #[cfg(feature = "task-sql")]
    Business(SqlTaskStoreConfig),
    #[cfg(feature = "task-redis")]
    Redis(kxed_runtime::task::storage::RedisTaskStoreConfig),
}

impl TaskStorageBackend {
    pub(crate) fn configure(
        self,
        plugin: kxed_runtime::task::TaskPlugin,
    ) -> kxed_runtime::task::TaskPlugin {
        match self {
            Self::Memory => plugin,
            #[cfg(feature = "task-sql")]
            Self::Sql(config) | Self::Business(config) => plugin.with_sql_storage(config),
            #[cfg(feature = "task-redis")]
            Self::Redis(config) => plugin.with_redis_storage(config),
        }
    }

    /// `tasks.storage.url` 显式指向内存 SQLite：Task 状态与维护状态都只在本进程。
    #[cfg(feature = "task-sql")]
    pub(crate) fn is_memory(&self) -> bool {
        matches!(self, Self::Sql(config) if config.is_memory())
    }

    /// Task 存储仅驻留进程内存（无持久化后端或指向内存 SQLite），进程重启后未完成记录即丢失。
    pub(crate) fn is_ephemeral(&self) -> bool {
        match self {
            Self::Memory => true,
            #[cfg(feature = "task-sql")]
            Self::Sql(config) | Self::Business(config) => config.is_memory(),
            #[cfg(feature = "task-redis")]
            Self::Redis(_) => false,
        }
    }

    /// 只给 URL 的 scheme，凭据与主机不出现在命令输出里。
    pub(crate) fn scheme(&self) -> &str {
        let url: &str = match self {
            Self::Memory => "memory",
            #[cfg(feature = "task-sql")]
            Self::Sql(config) | Self::Business(config) => config.url.expose_secret(),
            #[cfg(feature = "task-redis")]
            Self::Redis(config) => config.url.expose_secret(),
        };
        url.split_once(':').map_or(url, |(scheme, _)| scheme)
    }
}

pub(super) fn defaults() -> serde_json::Value {
    #[cfg(feature = "task-sqlite")]
    let url = Some(SqlTaskStoreConfig::default().url.expose_secret().to_owned());
    #[cfg(not(feature = "task-sqlite"))]
    let url: Option<String> = None;
    serde_json::json!({
        "backend": null,
        "url": url,
        "namespace": "kxed",
        "table_prefix": null,
        "max_connections": 4,
        "startup_timeout": "10s",
        "connect_timeout": "5s",
        "lease_duration": "30s",
        "poll_interval": null
    })
}

fn validate_table_prefix(prefix: &str) -> Result<(), ConfigError> {
    #[cfg(feature = "task-sql")]
    {
        kxed_runtime::task::storage::TaskTables::with_prefix(prefix)
            .map(drop)
            .map_err(storage_error)
    }
    #[cfg(not(feature = "task-sql"))]
    {
        let base = if prefix.ends_with('_') {
            prefix.to_owned()
        } else {
            format!("{prefix}_")
        };
        let longest = format!("{base}task_graph_children");
        let valid = !prefix.is_empty()
            && longest.len() <= 63
            && longest
                .bytes()
                .next()
                .is_some_and(|b| b.is_ascii_alphabetic() || b == b'_')
            && longest
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_');
        if valid {
            Ok(())
        } else {
            Err(super::config_error(
                "tasks",
                "storage.task table prefix must be non-empty and produce valid SQL identifiers (^[a-zA-Z_][a-zA-Z0-9_]{0,62}$)",
            ))
        }
    }
}

#[cfg(test)]
mod tests;
