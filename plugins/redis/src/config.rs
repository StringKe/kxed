use fred::clients::Pool;
use fred::prelude::{Builder, Config, ReconnectPolicy};
use kxed_core::plugin::{PluginError, PluginResult};
use kxed_core::{ConfigError, ConfigSection, ExposeSecret, SecretString};
use serde::Deserialize;
use serde_json::{json, Value};
use std::time::Duration;

const MAX_POOL_SIZE: usize = 256;
const MAX_TIMEOUT_MS: u64 = 300_000;
const MAX_HEALTH_INTERVAL_SECS: u64 = 86_400;
const MAX_COMMAND_BUFFER_LEN: usize = 65_536;
const MAX_TOTAL_COMMAND_BUFFER_LEN: usize = 1_048_576;
const MAX_RECONNECT_DELAY_MS: u32 = 300_000;
const MAX_RECONNECT_BACKOFF_BASE: u32 = 16;
const MAX_URL_BYTES: usize = 8_192;

#[derive(Deserialize)]
pub struct RedisConfig {
    pub url: SecretString,
    pub pool_size: usize,
    pub startup_timeout_ms: u64,
    pub connection_timeout_ms: u64,
    pub command_timeout_ms: u64,
    pub health_check_interval_secs: u64,
    pub health_check_timeout_ms: u64,
    pub max_command_buffer_len: usize,
    pub reconnect_max_attempts: u32,
    pub reconnect_min_delay_ms: u32,
    pub reconnect_max_delay_ms: u32,
    pub reconnect_backoff_base: u32,
}

impl ConfigSection for RedisConfig {
    const NAMESPACE: &'static str = "redis";

    fn defaults() -> Value {
        json!({
            "url": "",
            "pool_size": 8,
            "startup_timeout_ms": 10_000,
            "connection_timeout_ms": 5_000,
            "command_timeout_ms": 5_000,
            "health_check_interval_secs": 30,
            "health_check_timeout_ms": 2_000,
            "max_command_buffer_len": 10_000,
            "reconnect_max_attempts": 0,
            "reconnect_min_delay_ms": 100,
            "reconnect_max_delay_ms": 30_000,
            "reconnect_backoff_base": 2
        })
    }

    fn validate(&self) -> Result<(), ConfigError> {
        validate_url(self.url.expose_secret())?;
        validate_range("pool_size", self.pool_size as u64, 1, MAX_POOL_SIZE as u64)?;
        for (name, value) in [
            ("startup_timeout_ms", self.startup_timeout_ms),
            ("connection_timeout_ms", self.connection_timeout_ms),
            ("command_timeout_ms", self.command_timeout_ms),
            ("health_check_timeout_ms", self.health_check_timeout_ms),
        ] {
            validate_range(name, value, 1, MAX_TIMEOUT_MS)?;
        }
        validate_range(
            "health_check_interval_secs",
            self.health_check_interval_secs,
            1,
            MAX_HEALTH_INTERVAL_SECS,
        )?;
        validate_range(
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
        validate_range(
            "reconnect_min_delay_ms",
            self.reconnect_min_delay_ms as u64,
            1,
            MAX_RECONNECT_DELAY_MS as u64,
        )?;
        validate_range(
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
        validate_range(
            "reconnect_backoff_base",
            self.reconnect_backoff_base as u64,
            2,
            MAX_RECONNECT_BACKOFF_BASE as u64,
        )
    }
}

fn validate_url(value: &str) -> Result<(), ConfigError> {
    if value.is_empty()
        || value.len() > MAX_URL_BYTES
        || value.trim() != value
        || value.bytes().any(|byte| byte < 0x20 || byte == 0x7f)
        || !supported_scheme(value)
        || Config::from_url(value).is_err()
    {
        Err(section_error(
            "redis URL is invalid or unsupported; url must not exceed 8192 bytes",
        ))
    } else {
        Ok(())
    }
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

    pub(crate) fn build_pool(&self) -> PluginResult<Pool> {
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
        builder
            .build_pool(self.pool_size)
            .map_err(|_| redis_error("redis pool configuration is invalid"))
    }
}

fn section_error(message: impl Into<String>) -> ConfigError {
    ConfigError::Section {
        namespace: RedisConfig::NAMESPACE,
        message: message.into(),
    }
}

fn validate_range(name: &str, value: u64, min: u64, max: u64) -> Result<(), ConfigError> {
    if (min..=max).contains(&value) {
        Ok(())
    } else {
        Err(section_error(format!(
            "{name} must be between {min} and {max}"
        )))
    }
}

pub(crate) fn redis_error(message: &'static str) -> PluginError {
    PluginError::message(message)
}
