mod named;
mod session_preset;
mod sqlite;
#[cfg(all(
    test,
    any(
        feature = "seaorm-postgres",
        feature = "seaorm-mysql",
        feature = "seaorm-sqlite"
    )
))]
mod tests;

pub use named::NamedConnection;
pub use session_preset::{TiDbSessionPresetConfig, TiDbSessionPresetFailurePolicy};
pub use sqlite::SqliteJournalMode;

use kxed_core::{ConfigError, ConfigSection, ExposeSecret, SecretString};
use sea_orm::ConnectOptions;
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::time::Duration;

const MAX_CONNECTIONS: u32 = 256;
const MIN_TIMEOUT: Duration = Duration::from_millis(1);
const MAX_TIMEOUT: Duration = Duration::from_secs(300);
const MAX_HEALTH_INTERVAL: Duration = Duration::from_secs(86_400);
const MAX_HEALTH_CHECK_FAILURE_THRESHOLD: u64 = 100;
const MAX_RETENTION: Duration = Duration::from_secs(31_557_600);
const MAX_STATEMENT_TIMEOUT: Duration = Duration::from_secs(86_400);
const MAX_SLOW_STATEMENT_THRESHOLD: Duration = Duration::from_secs(60);
const MAX_URL_BYTES: usize = 8_192;
/// 取出前不逐次 ping；空闲这么久的连接可能已被服务端或中间设备断开，借出前探活一次。
pub(crate) const IDLE_PING_AFTER: Duration = Duration::from_secs(60);

/// 数据库主池、具名连接、读写分离与健康探测配置段（`database.*`）。
#[derive(Deserialize)]
#[non_exhaustive]
pub struct DatabaseConfig {
    pub url: SecretString,
    pub max_connections: u32,
    pub min_connections: u32,
    #[serde(with = "kxed_duration")]
    pub startup_timeout: Duration,
    /// SQLx 的 acquire 期限同时约束建连，没有独立的建连超时。
    #[serde(with = "kxed_duration")]
    pub acquire_timeout: Duration,
    #[serde(with = "kxed_duration")]
    pub idle_timeout: Option<Duration>,
    #[serde(with = "kxed_duration")]
    pub max_lifetime: Option<Duration>,
    #[serde(with = "kxed_duration")]
    pub statement_timeout: Option<Duration>,
    #[serde(with = "kxed_duration")]
    pub health_check_interval: Duration,
    #[serde(with = "kxed_duration")]
    pub health_check_timeout: Duration,
    pub health_check_failure_threshold: u32,
    /// 归还 ping 要先读完被取消语句的剩余结果，慢库上需要比健康探测更宽的期限。
    #[serde(with = "kxed_duration")]
    pub release_ping_timeout: Option<Duration>,
    /// URL 可能本来就指向只读副本，所以默认不检查；开启后连到只读节点算探测失败，归还的连接被关闭。
    pub require_writable: bool,
    pub sqlx_logging: bool,
    /// 执行不短于这个时长的语句写一条慢语句日志，只带 SQL 文本与耗时，不带绑定参数；`0s` 关闭。
    #[serde(with = "kxed_duration")]
    pub slow_statement_threshold: Duration,
    pub slow_statement_level: SlowStatementLevel,
    pub sqlite_journal_mode: Option<SqliteJournalMode>,
    /// `database.connections.<name>`：随 plugin 一起建池、检查与关池的其他数据库，`ctx.db_of(name)` 取用。
    #[serde(default)]
    pub connections: BTreeMap<String, NamedConnection>,
    /// `ctx.read_db()` 取的具名连接，必须是 `connections` 里的名字；不设时 `read_db` 就是主库。
    pub read_connection: Option<String>,
    /// 仅由 `DatabaseConfig::connection(name)` 填入，主库不接受该配置项。
    #[serde(skip)]
    pub(crate) tidb_session_preset: TiDbSessionPresetConfig,
}

/// 慢语句日志的级别，日志 target 是 `sqlx::query`。
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum SlowStatementLevel {
    Trace,
    Debug,
    Info,
    Warn,
    Error,
}

impl SlowStatementLevel {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Trace => "trace",
            Self::Debug => "debug",
            Self::Info => "info",
            Self::Warn => "warn",
            Self::Error => "error",
        }
    }
}

impl From<SlowStatementLevel> for log::LevelFilter {
    fn from(level: SlowStatementLevel) -> Self {
        match level {
            SlowStatementLevel::Trace => Self::Trace,
            SlowStatementLevel::Debug => Self::Debug,
            SlowStatementLevel::Info => Self::Info,
            SlowStatementLevel::Warn => Self::Warn,
            SlowStatementLevel::Error => Self::Error,
        }
    }
}

kxed_core::config_section!(
    DatabaseConfig,
    owners = [crate::seaorm::SeaOrmPlugin],
    secret_keys = ["url", "connections"]
);

impl ConfigSection for DatabaseConfig {
    const NAMESPACE: &'static str = "database";

    fn defaults() -> Value {
        json!({
            "url": "",
            "max_connections": 20,
            "min_connections": 1,
            "startup_timeout": "10s",
            "acquire_timeout": "5s",
            "idle_timeout": "10m",
            "max_lifetime": "30m",
            "statement_timeout": "30s",
            "health_check_interval": "30s",
            "health_check_timeout": "2s",
            "health_check_failure_threshold": 3,
            "release_ping_timeout": null,
            "require_writable": false,
            "sqlx_logging": false,
            "slow_statement_threshold": "0s",
            "slow_statement_level": "warn",
            "sqlite_journal_mode": null,
            "connections": {},
            "read_connection": null
        })
    }

    fn validate(&self) -> Result<(), ConfigError> {
        validate_url(self.url.expose_secret())?;
        if self.sqlite_journal_mode.is_some() && !self.url.expose_secret().starts_with("sqlite:") {
            return Err(section_error(
                "sqlite_journal_mode requires a sqlite database URL",
            ));
        }
        if self.require_writable && !has_primary(self.url.expose_secret()) {
            return Err(section_error(
                "require_writable requires a postgres or mysql database URL",
            ));
        }
        if self.tidb_session_preset.enabled && !self.url.expose_secret().starts_with("mysql:") {
            return Err(section_error(
                "tidb_session_preset requires a mysql database URL",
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
            ("startup_timeout", self.startup_timeout),
            ("acquire_timeout", self.acquire_timeout),
            ("health_check_timeout", self.health_check_timeout),
        ] {
            validate_duration(name, value, MIN_TIMEOUT, MAX_TIMEOUT)?;
        }
        validate_duration(
            "health_check_interval",
            self.health_check_interval,
            Duration::from_secs(1),
            MAX_HEALTH_INTERVAL,
        )?;
        ConfigError::ensure_range(
            DatabaseConfig::NAMESPACE,
            "health_check_failure_threshold",
            u64::from(self.health_check_failure_threshold),
            1,
            MAX_HEALTH_CHECK_FAILURE_THRESHOLD,
        )?;
        for (name, value, min, max) in [
            (
                "release_ping_timeout",
                self.release_ping_timeout,
                MIN_TIMEOUT,
                MAX_TIMEOUT,
            ),
            (
                "idle_timeout",
                self.idle_timeout,
                Duration::from_secs(1),
                MAX_RETENTION,
            ),
            (
                "max_lifetime",
                self.max_lifetime,
                Duration::from_secs(1),
                MAX_RETENTION,
            ),
            (
                "statement_timeout",
                self.statement_timeout,
                MIN_TIMEOUT,
                MAX_STATEMENT_TIMEOUT,
            ),
        ] {
            if let Some(value) = value {
                validate_duration(name, value, min, max)?;
            }
        }
        let slow = self.slow_statement_threshold;
        if !slow.is_zero() && !(MIN_TIMEOUT..=MAX_SLOW_STATEMENT_THRESHOLD).contains(&slow) {
            return Err(section_error(
                "slow_statement_threshold must be 0s (off) or between 1ms and 1m",
            ));
        }
        named::validate(self)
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
    (cfg!(feature = "seaorm-postgres") && matches!(scheme, "postgres" | "postgresql"))
        || (cfg!(feature = "seaorm-mysql") && scheme == "mysql")
        || (cfg!(feature = "seaorm-sqlite") && scheme == "sqlite")
}

pub(crate) fn is_postgres(value: &str) -> bool {
    matches!(value.split_once(':'), Some(("postgres" | "postgresql", _)))
}

fn has_primary(value: &str) -> bool {
    is_postgres(value) || value.starts_with("mysql:")
}

impl DatabaseConfig {
    /// 未配置时取健康探测与 acquire 期限中较长的一个。
    pub fn release_ping_timeout(&self) -> Duration {
        self.release_ping_timeout
            .unwrap_or(self.health_check_timeout.max(self.acquire_timeout))
    }

    pub(crate) fn connect_options(&self) -> ConnectOptions {
        self.connect_options_with_dialect().0
    }

    pub(crate) fn connect_options_with_dialect(
        &self,
    ) -> (
        ConnectOptions,
        crate::seaorm::pool::dialect::PoolDialectHandle,
    ) {
        let mut options = ConnectOptions::new(self.url.expose_secret().to_owned());
        options
            .max_connections(self.max_connections)
            .min_connections(self.min_connections)
            .acquire_timeout(self.acquire_timeout)
            .sqlx_logging(self.sqlx_logging)
            .test_before_acquire_if_idle_for(IDLE_PING_AFTER);
        options.idle_timeout(self.idle_timeout);
        options.max_lifetime(self.max_lifetime);
        self.log_slow_statements(&mut options);
        #[cfg(feature = "seaorm-sqlite")]
        sqlite::apply(&mut options, self.sqlite_journal_mode, self.acquire_timeout);
        let dialect = crate::seaorm::pool::release::install_with_dialect(
            &mut options,
            self.release_ping_timeout(),
            self.require_writable,
            self.statement_timeout,
            self.tidb_session_preset,
        );
        (options, dialect)
    }

    /// 只开慢语句时普通语句的级别设为 off，日志里只有超过阈值的语句；`sqlx_logging = true` 时普通语句按 info 打印。
    fn log_slow_statements(&self, options: &mut ConnectOptions) {
        if self.slow_statement_threshold.is_zero() {
            return;
        }
        if !self.sqlx_logging {
            options
                .sqlx_logging(true)
                .sqlx_logging_level(log::LevelFilter::Off);
        }
        options.sqlx_slow_statements_logging_settings(
            self.slow_statement_level.into(),
            self.slow_statement_threshold,
        );
    }

    pub(crate) fn probe_connect_options(&self) -> ConnectOptions {
        let mut options = self.connect_options();
        options
            .max_connections(1)
            .min_connections(0)
            .acquire_timeout(self.health_check_timeout)
            .connect_lazy(true);
        options
    }
}

fn validate_duration(
    name: &str,
    value: Duration,
    min: Duration,
    max: Duration,
) -> Result<(), ConfigError> {
    ConfigError::ensure_duration_range(DatabaseConfig::NAMESPACE, name, value, min, max)
}

fn section_error(message: impl Into<String>) -> ConfigError {
    ConfigError::Section {
        namespace: DatabaseConfig::NAMESPACE,
        message: message.into(),
    }
}
