use fred::clients::{Client, Pool};
use fred::error::{Error, ErrorKind};
use fred::prelude::{Builder, Config, ReconnectPolicy};
use fred::socket2::TcpKeepalive;
use fred::types::config::UnresponsiveConfig;
use kxed_core::plugin::{PluginError, PluginResult};
use kxed_core::{ConfigError, ConfigSection, ExposeSecret, SecretString};
use serde::Deserialize;
use serde_json::{json, Value};
use std::time::Duration;

const MAX_POOL_SIZE: usize = 256;
const MAX_TIMEOUT_MS: u64 = 300_000;
const MAX_HEALTH_INTERVAL_SECS: u64 = 86_400;
const MAX_HEALTH_FAILURE_THRESHOLD: u64 = 100;
const MAX_COMMAND_BUFFER_LEN: usize = 65_536;
const MAX_TOTAL_COMMAND_BUFFER_LEN: usize = 1_048_576;
const MAX_RECONNECT_DELAY_MS: u32 = 300_000;
const MAX_RECONNECT_BACKOFF_BASE: u32 = 16;
const MAX_URL_BYTES: usize = 8_192;
const KEEPALIVE_IDLE: Duration = Duration::from_secs(15);
const KEEPALIVE_INTERVAL: Duration = Duration::from_secs(5);

#[derive(Deserialize)]
pub struct RedisConfig {
    pub url: SecretString,
    pub pool_size: usize,
    pub startup_timeout_ms: u64,
    pub connection_timeout_ms: u64,
    pub command_timeout_ms: u64,
    pub health_check_interval_secs: u64,
    pub health_check_timeout_ms: u64,
    pub health_failure_threshold: u32,
    pub max_command_buffer_len: usize,
    pub reconnect_max_attempts: u32,
    pub reconnect_min_delay_ms: u32,
    pub reconnect_max_delay_ms: u32,
    pub reconnect_backoff_base: u32,
    #[cfg(feature = "replicas")]
    pub replica: ReplicaSection,
}

// WHY: replicas feature 只解锁 Pool::replicas() 的读入口，读偏好本身必须由配置决定，否则运维无法关掉 lazy 连接或 primary fallback
#[cfg(feature = "replicas")]
#[derive(Deserialize)]
pub struct ReplicaSection {
    pub lazy_connections: bool,
    pub primary_fallback: bool,
    pub ignore_reconnection_errors: bool,
}

impl ConfigSection for RedisConfig {
    const NAMESPACE: &'static str = "redis";

    fn defaults() -> Value {
        let mut defaults = json!({
            "url": "",
            "pool_size": 8,
            "startup_timeout_ms": 10_000,
            "connection_timeout_ms": 5_000,
            "command_timeout_ms": 5_000,
            "health_check_interval_secs": 30,
            "health_check_timeout_ms": 2_000,
            "health_failure_threshold": 3,
            "max_command_buffer_len": 10_000,
            "reconnect_max_attempts": 0,
            "reconnect_min_delay_ms": 100,
            "reconnect_max_delay_ms": 30_000,
            "reconnect_backoff_base": 2
        });
        replica_defaults(&mut defaults);
        defaults
    }

    fn validate(&self) -> Result<(), ConfigError> {
        validate_url(self.url.expose_secret())?;
        ConfigError::ensure_range(
            Self::NAMESPACE,
            "pool_size",
            self.pool_size as u64,
            1,
            MAX_POOL_SIZE as u64,
        )?;
        for (name, value) in [
            ("startup_timeout_ms", self.startup_timeout_ms),
            ("connection_timeout_ms", self.connection_timeout_ms),
            ("command_timeout_ms", self.command_timeout_ms),
            ("health_check_timeout_ms", self.health_check_timeout_ms),
        ] {
            ConfigError::ensure_range(Self::NAMESPACE, name, value, 1, MAX_TIMEOUT_MS)?;
        }
        ConfigError::ensure_range(
            Self::NAMESPACE,
            "health_check_interval_secs",
            self.health_check_interval_secs,
            1,
            MAX_HEALTH_INTERVAL_SECS,
        )?;
        ConfigError::ensure_range(
            Self::NAMESPACE,
            "health_failure_threshold",
            u64::from(self.health_failure_threshold),
            1,
            MAX_HEALTH_FAILURE_THRESHOLD,
        )?;
        ConfigError::ensure_range(
            Self::NAMESPACE,
            "max_command_buffer_len",
            self.max_command_buffer_len as u64,
            1,
            MAX_COMMAND_BUFFER_LEN as u64,
        )?;
        let total_buffer = self.pool_size.checked_mul(self.max_command_buffer_len);
        if total_buffer.is_none_or(|total| total > MAX_TOTAL_COMMAND_BUFFER_LEN) {
            return Err(section_error(
                "pool_size multiplied by max_command_buffer_len must not exceed 1048576",
            ));
        }
        ConfigError::ensure_range(
            Self::NAMESPACE,
            "reconnect_min_delay_ms",
            self.reconnect_min_delay_ms as u64,
            1,
            MAX_RECONNECT_DELAY_MS as u64,
        )?;
        ConfigError::ensure_range(
            Self::NAMESPACE,
            "reconnect_max_delay_ms",
            self.reconnect_max_delay_ms as u64,
            1,
            MAX_RECONNECT_DELAY_MS as u64,
        )?;
        if self.reconnect_min_delay_ms > self.reconnect_max_delay_ms {
            return Err(section_error(
                "reconnect_min_delay_ms must not exceed reconnect_max_delay_ms",
            ));
        }
        ConfigError::ensure_range(
            Self::NAMESPACE,
            "reconnect_backoff_base",
            self.reconnect_backoff_base as u64,
            2,
            MAX_RECONNECT_BACKOFF_BASE as u64,
        )?;
        self.validate_replica()
    }
}

#[cfg(feature = "replicas")]
fn replica_defaults(defaults: &mut Value) {
    let Some(map) = defaults.as_object_mut() else {
        return;
    };
    map.insert(
        "replica".to_owned(),
        json!({
            "lazy_connections": true,
            "primary_fallback": true,
            "ignore_reconnection_errors": true
        }),
    );
}

#[cfg(not(feature = "replicas"))]
fn replica_defaults(_defaults: &mut Value) {}

impl RedisConfig {
    #[cfg(feature = "replicas")]
    fn validate_replica(&self) -> Result<(), ConfigError> {
        if self.replica.ignore_reconnection_errors && !self.replica.primary_fallback {
            return Err(section_error(
                "replica.ignore_reconnection_errors requires replica.primary_fallback",
            ));
        }
        Ok(())
    }

    #[cfg(not(feature = "replicas"))]
    fn validate_replica(&self) -> Result<(), ConfigError> {
        Ok(())
    }
}

fn validate_url(value: &str) -> Result<(), ConfigError> {
    let invalid =
        || section_error("redis URL is invalid or unsupported; url must not exceed 8192 bytes");
    if value.is_empty()
        || value.len() > MAX_URL_BYTES
        || value.trim() != value
        || value.bytes().any(|byte| byte < 0x20 || byte == 0x7f)
        || !supported_scheme(value)
    {
        return Err(invalid());
    }
    match Config::from_url(value) {
        Ok(_) => Ok(()),
        // WHY: rediss/valkeys 在解析 URL 时就加载系统根证书，证书库读取失败不是 URL 写错
        Err(error) if is_tls(&error) => Err(section_error(format!(
            "redis TLS configuration could not be loaded: {}",
            error.details()
        ))),
        Err(_) => Err(invalid()),
    }
}

#[cfg(any(feature = "rustls", feature = "rustls-ring"))]
fn is_tls(error: &Error) -> bool {
    matches!(error.kind(), ErrorKind::Tls)
}

#[cfg(not(any(feature = "rustls", feature = "rustls-ring")))]
fn is_tls(_error: &Error) -> bool {
    false
}

fn supported_scheme(value: &str) -> bool {
    let Some((scheme, _)) = value.split_once("://") else {
        return false;
    };
    let known = matches!(
        scheme,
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
    );
    let tls = scheme.starts_with("rediss") || scheme.starts_with("valkeys");
    let unix = scheme.ends_with("+unix");
    known
        && (!tls || cfg!(any(feature = "rustls", feature = "rustls-ring")))
        && (!unix || cfg!(feature = "unix-sockets"))
}

impl RedisConfig {
    pub fn startup_timeout(&self) -> Duration {
        Duration::from_millis(self.startup_timeout_ms)
    }

    pub fn health_check_interval(&self) -> Duration {
        Duration::from_secs(self.health_check_interval_secs)
    }

    pub fn health_check_timeout(&self) -> Duration {
        Duration::from_millis(self.health_check_timeout_ms)
    }

    fn unresponsive(&self) -> UnresponsiveConfig {
        let command_timeout = Duration::from_millis(self.command_timeout_ms);
        UnresponsiveConfig {
            max_timeout: Some(command_timeout),
            interval: (command_timeout / 3).max(Duration::from_millis(10)),
        }
    }

    pub(crate) fn build_pool(&self) -> PluginResult<Pool> {
        self.builder()?
            .build_pool(self.pool_size)
            .map_err(|_| redis_error("redis pool configuration is invalid"))
    }

    /// 探测独占的单连接 client：业务命令排满 pool 的队列时，探测仍能拿到响应。
    pub(crate) fn build_probe(&self) -> PluginResult<Client> {
        self.builder()?
            .build()
            .map_err(|_| redis_error("redis probe client configuration is invalid"))
    }

    fn builder(&self) -> PluginResult<Builder> {
        let mut config = Config::from_url(self.url.expose_secret())
            .map_err(|_| redis_error("redis URL is invalid or unsupported"))?;
        config.fail_fast = true;
        let mut builder = Builder::from_config(config);
        builder
            .with_connection_config(|connection| {
                connection.connection_timeout = Duration::from_millis(self.connection_timeout_ms);
                connection.internal_command_timeout =
                    Duration::from_millis(self.command_timeout_ms);
                connection.max_command_buffer_len = self.max_command_buffer_len;
                connection.tcp.nodelay = Some(true);
                // 命令超时不会断开连接；只有 unresponsive 检查会强制重连，黑洞主节点才不必等内核重传耗尽。
                connection.unresponsive = self.unresponsive();
                connection.tcp.keepalive = Some(
                    TcpKeepalive::new()
                        .with_time(KEEPALIVE_IDLE)
                        .with_interval(KEEPALIVE_INTERVAL),
                );
                // unresponsive 按最近一次写入计时，持续写入的连接靠内核在未确认数据超时后断开。
                #[cfg(any(target_os = "android", target_os = "fuchsia", target_os = "linux"))]
                {
                    connection.tcp.user_timeout =
                        Some(Duration::from_millis(self.command_timeout_ms));
                }
                #[cfg(feature = "replicas")]
                {
                    connection.replica.lazy_connections = self.replica.lazy_connections;
                    connection.replica.primary_fallback = self.replica.primary_fallback;
                    connection.replica.ignore_reconnection_errors =
                        self.replica.ignore_reconnection_errors;
                }
            })
            .with_performance_config(|performance| {
                performance.default_command_timeout =
                    Duration::from_millis(self.command_timeout_ms);
            })
            .set_policy(ReconnectPolicy::new_exponential(
                self.reconnect_max_attempts,
                self.reconnect_min_delay_ms,
                self.reconnect_max_delay_ms,
                self.reconnect_backoff_base,
            ));
        Ok(builder)
    }
}

fn section_error(message: impl Into<String>) -> ConfigError {
    ConfigError::Section {
        namespace: RedisConfig::NAMESPACE,
        message: message.into(),
    }
}

pub(crate) fn redis_error(message: &'static str) -> PluginError {
    PluginError::message(message)
}

/// 连接、认证、TLS 与服务端错误的原文不含 credentials，保留它才能区分故障类别；
/// Config/Url 类错误可能回显 URL 中的节点地址，只保留 kind。
pub(crate) fn fred_error(context: &str, error: &Error) -> PluginError {
    match error.kind() {
        ErrorKind::Config | ErrorKind::Url => {
            PluginError::message(format!("{context}: {}", error.kind().to_str()))
        }
        _ => PluginError::message(format!("{context}: {error}")),
    }
}
