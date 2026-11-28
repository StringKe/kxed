use crate::redis::url;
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
const MIN_TIMEOUT: Duration = Duration::from_millis(1);
const MAX_TIMEOUT: Duration = Duration::from_secs(300);
const MAX_HEALTH_INTERVAL: Duration = Duration::from_secs(86_400);
const MAX_HEALTH_CHECK_FAILURE_THRESHOLD: u64 = 100;
const MAX_COMMAND_BUFFER_LEN: usize = 65_536;
const MAX_TOTAL_COMMAND_BUFFER_LEN: usize = 1_048_576;
const MAX_RECONNECT_BACKOFF_BASE: u32 = 16;
const KEEPALIVE_IDLE: Duration = Duration::from_secs(15);
const KEEPALIVE_INTERVAL: Duration = Duration::from_secs(5);

/// `redis` 配置段：连接地址、有界池容量、超时预算、健康探测与指数退避重连参数。
#[derive(Deserialize)]
#[non_exhaustive]
pub struct RedisConfig {
    pub url: SecretString,
    pub pool_size: usize,
    #[serde(with = "kxed_duration")]
    pub startup_timeout: Duration,
    #[serde(with = "kxed_duration")]
    pub connect_timeout: Duration,
    #[serde(with = "kxed_duration")]
    pub command_timeout: Duration,
    #[serde(with = "kxed_duration")]
    pub health_check_interval: Duration,
    #[serde(with = "kxed_duration")]
    pub health_check_timeout: Duration,
    pub health_check_failure_threshold: u32,
    pub max_command_buffer_len: usize,
    pub reconnect_max_attempts: u32,
    #[serde(with = "kxed_duration")]
    pub reconnect_initial_backoff: Duration,
    #[serde(with = "kxed_duration")]
    pub reconnect_max_backoff: Duration,
    pub reconnect_backoff_base: u32,
    #[cfg(feature = "redis-replicas")]
    #[cfg_attr(docsrs, doc(cfg(feature = "redis-replicas")))]
    pub replica: RedisReplicaConfig,
}

/// 从库读路由配置，显式控制惰性建连、主节点回退与重连错误忽略策略。
#[cfg(feature = "redis-replicas")]
#[derive(Deserialize)]
#[non_exhaustive]
pub struct RedisReplicaConfig {
    pub lazy_connections: bool,
    pub primary_fallback: bool,
    pub ignore_reconnection_errors: bool,
}

kxed_core::config_section!(
    RedisConfig,
    owners = [crate::redis::RedisPlugin],
    secret_keys = ["url"]
);

impl ConfigSection for RedisConfig {
    const NAMESPACE: &'static str = "redis";

    fn defaults() -> Value {
        let mut defaults = json!({
            "url": "",
            "pool_size": 8,
            "startup_timeout": "10s",
            "connect_timeout": "5s",
            "command_timeout": "5s",
            "health_check_interval": "30s",
            "health_check_timeout": "2s",
            "health_check_failure_threshold": 3,
            "max_command_buffer_len": 10_000,
            "reconnect_max_attempts": 0,
            "reconnect_initial_backoff": "100ms",
            "reconnect_max_backoff": "30s",
            "reconnect_backoff_base": 2
        });
        replica_defaults(&mut defaults);
        defaults
    }

    fn validate(&self) -> Result<(), ConfigError> {
        url::validate(self.url.expose_secret())?;
        ConfigError::ensure_range(
            Self::NAMESPACE,
            "pool_size",
            self.pool_size as u64,
            1,
            MAX_POOL_SIZE as u64,
        )?;
        for (name, value) in [
            ("startup_timeout", self.startup_timeout),
            ("connect_timeout", self.connect_timeout),
            ("command_timeout", self.command_timeout),
            ("health_check_timeout", self.health_check_timeout),
            ("reconnect_initial_backoff", self.reconnect_initial_backoff),
            ("reconnect_max_backoff", self.reconnect_max_backoff),
        ] {
            ConfigError::ensure_duration_range(
                Self::NAMESPACE,
                name,
                value,
                MIN_TIMEOUT,
                MAX_TIMEOUT,
            )?;
        }
        ConfigError::ensure_duration_range(
            Self::NAMESPACE,
            "health_check_interval",
            self.health_check_interval,
            Duration::from_secs(1),
            MAX_HEALTH_INTERVAL,
        )?;
        ConfigError::ensure_range(
            Self::NAMESPACE,
            "health_check_failure_threshold",
            u64::from(self.health_check_failure_threshold),
            1,
            MAX_HEALTH_CHECK_FAILURE_THRESHOLD,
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
        if self.reconnect_initial_backoff > self.reconnect_max_backoff {
            return Err(section_error(
                "reconnect_initial_backoff must not exceed reconnect_max_backoff",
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

#[cfg(feature = "redis-replicas")]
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

#[cfg(not(feature = "redis-replicas"))]
fn replica_defaults(_defaults: &mut Value) {}

impl RedisConfig {
    #[cfg(feature = "redis-replicas")]
    fn validate_replica(&self) -> Result<(), ConfigError> {
        if self.replica.ignore_reconnection_errors && !self.replica.primary_fallback {
            return Err(section_error(
                "replica.ignore_reconnection_errors requires replica.primary_fallback",
            ));
        }
        Ok(())
    }

    #[cfg(not(feature = "redis-replicas"))]
    fn validate_replica(&self) -> Result<(), ConfigError> {
        Ok(())
    }
}

impl RedisConfig {
    /// `url` 为空表示本部署不用 Redis。
    pub fn is_configured(&self) -> bool {
        !self.url.expose_secret().is_empty()
    }

    fn unresponsive(&self) -> UnresponsiveConfig {
        let command_timeout = self.command_timeout;
        UnresponsiveConfig {
            max_timeout: Some(command_timeout),
            interval: (command_timeout / 3).max(Duration::from_millis(10)),
        }
    }

    pub(crate) fn build_pool(&self, client: Config) -> PluginResult<Pool> {
        self.builder(client)
            .build_pool(self.pool_size)
            .map_err(|_| PluginError::config("redis pool configuration is invalid"))
    }

    /// 探测独占的单连接 client：业务命令排满 pool 的队列时，探测仍能拿到响应。
    pub(crate) fn build_probe(&self, client: Config) -> PluginResult<Client> {
        self.builder(client)
            .build()
            .map_err(|_| PluginError::config("redis probe client configuration is invalid"))
    }

    fn builder(&self, mut config: Config) -> Builder {
        config.fail_fast = true;
        let mut builder = Builder::from_config(config);
        builder
            .with_connection_config(|connection| {
                connection.connection_timeout = self.connect_timeout;
                connection.internal_command_timeout = self.command_timeout;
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
                    connection.tcp.user_timeout = Some(self.command_timeout);
                }
                #[cfg(feature = "redis-replicas")]
                {
                    connection.replica.lazy_connections = self.replica.lazy_connections;
                    connection.replica.primary_fallback = self.replica.primary_fallback;
                    connection.replica.ignore_reconnection_errors =
                        self.replica.ignore_reconnection_errors;
                }
            })
            .with_performance_config(|performance| {
                performance.default_command_timeout = self.command_timeout;
            })
            .set_policy(ReconnectPolicy::new_exponential(
                self.reconnect_max_attempts,
                whole_ms(self.reconnect_initial_backoff),
                whole_ms(self.reconnect_max_backoff),
                self.reconnect_backoff_base,
            ));
        builder
    }
}

/// fred 的重连策略按 u32 毫秒计；校验已把取值限制在 300s 以内。
fn whole_ms(duration: Duration) -> u32 {
    u32::try_from(duration.as_millis()).unwrap_or(u32::MAX)
}

pub(crate) fn section_error(message: impl Into<String>) -> ConfigError {
    ConfigError::Section {
        namespace: RedisConfig::NAMESPACE,
        message: message.into(),
    }
}

pub(crate) fn redis_error(message: &'static str) -> PluginError {
    PluginError::message(message)
}

/// 连接、认证、TLS 与服务端错误保留原文以区分故障类别；`Config`/`Url` 类错误仅保留错误分类以避免回显节点地址。
pub(crate) fn fred_error(context: &str, error: &Error) -> PluginError {
    match error.kind() {
        ErrorKind::Config | ErrorKind::Url => {
            PluginError::message(format!("{context}: {}", error.kind().to_str()))
        }
        _ => PluginError::message(format!("{context}: {error}")),
    }
}
