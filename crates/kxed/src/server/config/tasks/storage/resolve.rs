use super::{StorageBackendKind, StorageSection, TaskStorageBackend};
#[cfg(any(feature = "task-redis", feature = "task-sql"))]
use super::{is_redis_scheme, url_scheme};
#[cfg(any(feature = "task-redis", feature = "task-sql"))]
use kxed_core::ExposeSecret;
use kxed_core::{ConfigError, SecretString};
#[cfg(feature = "task-sql")]
use kxed_runtime::task::storage::SqlTaskStoreConfig;

impl StorageSection {
    #[cfg(any(feature = "task-redis", feature = "task-sql"))]
    fn explicit_url(
        &self,
        repository: &kxed_core::ConfigRepository,
    ) -> Result<Option<&SecretString>, ConfigError> {
        if !repository.contains("tasks.storage.url")? {
            return Ok(None);
        }
        Ok(self
            .url
            .as_ref()
            .filter(|url| !url.expose_secret().trim().is_empty()))
    }

    pub(crate) fn resolve(
        &self,
        repository: &kxed_core::ConfigRepository,
    ) -> Result<TaskStorageBackend, ConfigError> {
        let namespace = self.effective_namespace(repository)?;
        match self.backend {
            Some(StorageBackendKind::Memory) => Ok(TaskStorageBackend::Memory),
            Some(StorageBackendKind::Redis) => self.resolve_redis(repository, &namespace),
            Some(StorageBackendKind::Sql) => self.resolve_sql(repository, &namespace),
            None => match business_database(repository)? {
                Some(url) => self.resolve_business(&url, &namespace),
                None => {
                    let backend = self.backend_with_namespace(&namespace)?;
                    Self::validate_backend(backend.clone())?;
                    Ok(backend)
                }
            },
        }
    }

    fn resolve_business(
        &self,
        url: &SecretString,
        namespace: &str,
    ) -> Result<TaskStorageBackend, ConfigError> {
        let backend = match self.backend_at_with_namespace(url, namespace)? {
            #[cfg(feature = "task-sql")]
            TaskStorageBackend::Sql(config) => {
                TaskStorageBackend::Business(config.with_shared_file())
            }
            backend => backend,
        };
        Self::validate_backend(backend.clone())?;
        Ok(backend)
    }

    fn resolve_redis(
        &self,
        repository: &kxed_core::ConfigRepository,
        namespace: &str,
    ) -> Result<TaskStorageBackend, ConfigError> {
        #[cfg(not(feature = "task-redis"))]
        {
            let _ = (repository, namespace);
            Err(super::super::config_error(
                "tasks",
                "storage.backend = \"redis\" requires the task-redis feature",
            ))
        }
        #[cfg(feature = "task-redis")]
        {
            let url = if let Some(explicit) = self.explicit_url(repository)? {
                if !is_redis_scheme(url_scheme(explicit).as_deref()) {
                    return Err(super::super::config_error(
                        "tasks",
                        "storage.backend = \"redis\" requires a Redis or Valkey storage.url (redis, rediss, valkey, valkeys, their -cluster or -sentinel variants, or redis+unix and valkey+unix)",
                    ));
                }
                explicit.clone()
            } else if let Some(shared) = shared_redis_url(repository)? {
                if !is_redis_scheme(url_scheme(&shared).as_deref()) {
                    return Err(super::super::config_error(
                        "tasks",
                        "storage.backend = \"redis\" requires redis.url to use a Redis or Valkey scheme (redis, rediss, valkey, valkeys, their -cluster or -sentinel variants, or redis+unix and valkey+unix)",
                    ));
                }
                shared
            } else {
                return Err(super::super::config_error(
                    "tasks",
                    "storage.backend = \"redis\" requires tasks.storage.url or redis.url (register RedisPlugin and set redis.url, or set tasks.storage.url)",
                ));
            };
            let backend = self.backend_at_with_namespace(&url, namespace)?;
            Self::validate_backend(backend.clone())?;
            Ok(backend)
        }
    }

    fn resolve_sql(
        &self,
        repository: &kxed_core::ConfigRepository,
        namespace: &str,
    ) -> Result<TaskStorageBackend, ConfigError> {
        #[cfg(not(feature = "task-sql"))]
        {
            let _ = (repository, namespace);
            Err(super::super::config_error(
                "tasks",
                "storage.backend = \"sql\" requires the task-sql feature",
            ))
        }
        #[cfg(feature = "task-sql")]
        {
            if let Some(explicit) = self.explicit_url(repository)? {
                if is_redis_scheme(url_scheme(explicit).as_deref()) {
                    return Err(super::super::config_error(
                        "tasks",
                        "storage.backend = \"sql\" cannot use a redis:// or valkey:// storage.url",
                    ));
                }
                let backend = self.backend_at_with_namespace(explicit, namespace)?;
                Self::validate_backend(backend.clone())?;
                return Ok(backend);
            }
            if let Some(url) = business_database(repository)? {
                return self.resolve_business(&url, namespace);
            }
            if let Some(default_url) = self
                .url
                .as_ref()
                .filter(|url| !url.expose_secret().trim().is_empty())
            {
                let backend = self.backend_at_with_namespace(default_url, namespace)?;
                Self::validate_backend(backend.clone())?;
                return Ok(backend);
            }
            Err(super::super::config_error(
                "tasks",
                "storage.backend = \"sql\" requires tasks.storage.url, database.url, or the task-sqlite feature",
            ))
        }
    }
}

#[cfg(feature = "task-redis")]
fn shared_redis_url(
    repository: &kxed_core::ConfigRepository,
) -> Result<Option<SecretString>, ConfigError> {
    if !repository.contains("redis.url")? {
        return Ok(None);
    }
    let url: SecretString = repository.get("redis.url")?;
    Ok((!url.expose_secret().trim().is_empty()).then_some(url))
}

/// 没编入 SQL Task 存储时没有业务库可沿用。
#[cfg(not(feature = "task-sql"))]
fn business_database(_: &kxed_core::ConfigRepository) -> Result<Option<SecretString>, ConfigError> {
    Ok(None)
}

/// 业务库是 SQL 库时 `.within(&txn)` 不必把同一个 URL 写两遍。
#[cfg(feature = "task-sql")]
fn business_database(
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
    let memory = SqlTaskStoreConfig::default()
        .with_url(url.clone())
        .is_default_or_memory();
    Ok((sql && !memory).then_some(url))
}
