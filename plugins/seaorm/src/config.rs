use kxed_core::{ConfigError, ConfigSection, ExposeSecret, SecretString};
use sea_orm::ConnectOptions;
use serde::Deserialize;
use serde_json::{json, Value};
use std::time::Duration;

const MAX_CONNECTIONS: u32 = 256;
const MAX_TIMEOUT_MS: u64 = 300_000;
const MAX_HEALTH_INTERVAL_SECS: u64 = 86_400;
const MAX_HEALTH_FAILURE_THRESHOLD: u64 = 100;
const MAX_RETENTION_SECS: u64 = 31_536_000;
const MAX_STATEMENT_TIMEOUT_MS: u64 = 86_400_000;
const MAX_URL_BYTES: usize = 8_192;

#[derive(Deserialize)]
pub struct DatabaseConfig {
    pub url: SecretString,
    pub max_connections: u32,
    pub min_connections: u32,
    pub startup_timeout_ms: u64,
    /// SQLx 的 acquire 期限同时约束建连，没有独立的建连超时。
    pub acquire_timeout_ms: u64,
    pub idle_timeout_secs: Option<u64>,
    pub max_lifetime_secs: Option<u64>,
    pub statement_timeout_ms: Option<u64>,
    pub health_check_interval_secs: u64,
    pub health_check_timeout_ms: u64,
    pub health_failure_threshold: u32,
    /// 归还 ping 要先读完被取消语句的剩余结果，慢库上需要比健康探测更宽的期限。
    pub release_ping_timeout_ms: Option<u64>,
    pub sqlx_logging: bool,
    pub sqlite_journal_mode: Option<SqliteJournalMode>,
}

/// 默认的 rollback journal 下，一个停在读事务里的进程会让共用同一文件的其他进程写入持续 BUSY；
/// 多进程共用文件库时选 `wal`。不设置时沿用 SQLite 默认与文件已有的模式。
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum SqliteJournalMode {
    Delete,
    Truncate,
    Persist,
    Memory,
    Wal,
    Off,
}

impl ConfigSection for DatabaseConfig {
    const NAMESPACE: &'static str = "database";

    fn defaults() -> Value {
        json!({
            "url": "",
            "max_connections": 20,
            "min_connections": 1,
            "startup_timeout_ms": 10_000,
            "acquire_timeout_ms": 5_000,
            "idle_timeout_secs": 600,
            "max_lifetime_secs": 1_800,
            "statement_timeout_ms": null,
            "health_check_interval_secs": 30,
            "health_check_timeout_ms": 2_000,
            "health_failure_threshold": 3,
            "release_ping_timeout_ms": null,
            "sqlx_logging": false,
            "sqlite_journal_mode": null
        })
    }

    fn validate(&self) -> Result<(), ConfigError> {
        validate_url(self.url.expose_secret())?;
        if self.sqlite_journal_mode.is_some() && !self.url.expose_secret().starts_with("sqlite:") {
            return Err(section_error(
                "sqlite_journal_mode requires a sqlite database URL",
            ));
        }
        // WHY: SeaORM 只有 PostgreSQL driver 读取 statement_timeout，其他 backend 接受后不生效
        if self.statement_timeout_ms.is_some() && !is_postgres(self.url.expose_secret()) {
            return Err(section_error(
                "statement_timeout_ms requires a postgres database URL",
            ));
        }
        ConfigError::ensure_range(
            DatabaseConfig::NAMESPACE,
            "max_connections",
            u64::from(self.max_connections),
            1,
            u64::from(MAX_CONNECTIONS),
        )?;
        if self.min_connections > self.max_connections {
            return Err(section_error(
                "min_connections must not exceed max_connections",
            ));
        }
        for (name, value) in [
            ("startup_timeout_ms", self.startup_timeout_ms),
            ("acquire_timeout_ms", self.acquire_timeout_ms),
            ("health_check_timeout_ms", self.health_check_timeout_ms),
        ] {
            ConfigError::ensure_range(DatabaseConfig::NAMESPACE, name, value, 1, MAX_TIMEOUT_MS)?;
        }
        ConfigError::ensure_range(
            DatabaseConfig::NAMESPACE,
            "health_check_interval_secs",
            self.health_check_interval_secs,
            1,
            MAX_HEALTH_INTERVAL_SECS,
        )?;
        ConfigError::ensure_range(
            DatabaseConfig::NAMESPACE,
            "health_failure_threshold",
            u64::from(self.health_failure_threshold),
            1,
            MAX_HEALTH_FAILURE_THRESHOLD,
        )?;
        validate_optional(
            "release_ping_timeout_ms",
            self.release_ping_timeout_ms,
            MAX_TIMEOUT_MS,
        )?;
        validate_optional(
            "idle_timeout_secs",
            self.idle_timeout_secs,
            MAX_RETENTION_SECS,
        )?;
        validate_optional(
            "max_lifetime_secs",
            self.max_lifetime_secs,
            MAX_RETENTION_SECS,
        )?;
        validate_optional(
            "statement_timeout_ms",
            self.statement_timeout_ms,
            MAX_STATEMENT_TIMEOUT_MS,
        )
    }
}

fn validate_url(value: &str) -> Result<(), ConfigError> {
    if value.is_empty()
        || value.len() > MAX_URL_BYTES
        || value.trim() != value
        || value.bytes().any(|byte| byte < 0x20 || byte == 0x7f)
        || !supported_scheme(value)
    {
        Err(section_error(
            "database URL is invalid or unsupported; url must use a compiled backend and not exceed 8192 bytes",
        ))
    } else {
        Ok(())
    }
}

fn supported_scheme(value: &str) -> bool {
    let Some((scheme, _)) = value.split_once(':') else {
        return false;
    };
    (cfg!(feature = "postgres") && matches!(scheme, "postgres" | "postgresql"))
        || (cfg!(feature = "mysql") && scheme == "mysql")
        || (cfg!(feature = "sqlite") && scheme == "sqlite")
}

fn is_postgres(value: &str) -> bool {
    matches!(value.split_once(':'), Some(("postgres" | "postgresql", _)))
}

impl DatabaseConfig {
    pub fn startup_timeout(&self) -> Duration {
        Duration::from_millis(self.startup_timeout_ms)
    }

    pub fn health_check_interval(&self) -> Duration {
        Duration::from_secs(self.health_check_interval_secs)
    }

    pub fn health_check_timeout(&self) -> Duration {
        Duration::from_millis(self.health_check_timeout_ms)
    }

    pub fn release_ping_timeout(&self) -> Duration {
        Duration::from_millis(
            self.release_ping_timeout_ms
                .unwrap_or(self.health_check_timeout_ms.max(self.acquire_timeout_ms)),
        )
    }

    pub(crate) fn connect_options(&self) -> ConnectOptions {
        let mut options = ConnectOptions::new(self.url.expose_secret().to_owned());
        options
            .max_connections(self.max_connections)
            .min_connections(self.min_connections)
            .acquire_timeout(Duration::from_millis(self.acquire_timeout_ms))
            .sqlx_logging(self.sqlx_logging)
            .test_before_acquire(false);
        options.idle_timeout(self.idle_timeout_secs.map(Duration::from_secs));
        options.max_lifetime(self.max_lifetime_secs.map(Duration::from_secs));
        if let Some(timeout) = self.statement_timeout_ms {
            options.statement_timeout(Duration::from_millis(timeout));
        }
        #[cfg(feature = "sqlite")]
        if let Some(mode) = self.sqlite_journal_mode {
            options.map_sqlx_sqlite_opts(move |sqlite| sqlite.journal_mode(mode.into()));
        }
        self.bound_release_ping(&mut options);
        options
    }

    #[cfg_attr(
        not(any(feature = "postgres", feature = "mysql", feature = "sqlite")),
        allow(unused_variables)
    )]
    fn bound_release_ping(&self, options: &mut ConnectOptions) {
        let limit = self.release_ping_timeout();
        #[cfg(feature = "postgres")]
        options.map_sqlx_postgres_pool_opts(move |pool| {
            pool.after_release(move |connection, _| {
                Box::pin(crate::health::release_ping(connection, limit))
            })
        });
        #[cfg(feature = "mysql")]
        options.map_sqlx_mysql_pool_opts(move |pool| {
            pool.after_release(move |connection, _| {
                Box::pin(crate::health::release_ping(connection, limit))
            })
        });
        #[cfg(feature = "sqlite")]
        options.map_sqlx_sqlite_pool_opts(move |pool| {
            pool.after_release(move |connection, _| {
                Box::pin(crate::health::release_ping(connection, limit))
            })
        });
    }

    pub(crate) fn probe_connect_options(&self) -> ConnectOptions {
        let mut options = self.connect_options();
        options
            .max_connections(1)
            .min_connections(0)
            .acquire_timeout(self.health_check_timeout())
            .connect_lazy(true);
        options
    }
}

#[cfg(feature = "sqlite")]
impl From<SqliteJournalMode> for sea_orm::sqlx::sqlite::SqliteJournalMode {
    fn from(mode: SqliteJournalMode) -> Self {
        match mode {
            SqliteJournalMode::Delete => Self::Delete,
            SqliteJournalMode::Truncate => Self::Truncate,
            SqliteJournalMode::Persist => Self::Persist,
            SqliteJournalMode::Memory => Self::Memory,
            SqliteJournalMode::Wal => Self::Wal,
            SqliteJournalMode::Off => Self::Off,
        }
    }
}

fn validate_optional(name: &str, value: Option<u64>, max: u64) -> Result<(), ConfigError> {
    if let Some(value) = value {
        ConfigError::ensure_range(DatabaseConfig::NAMESPACE, name, value, 1, max)?;
    }
    Ok(())
}

fn section_error(message: impl Into<String>) -> ConfigError {
    ConfigError::Section {
        namespace: DatabaseConfig::NAMESPACE,
        message: message.into(),
    }
}
