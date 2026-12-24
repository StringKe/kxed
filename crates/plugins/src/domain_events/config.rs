use crate::domain_events::types::DomainEventRoute;
use crate::outbox::{BackoffSchedule, OutboxRelayPolicy};
use kxed_core::{ConfigError, ConfigSection};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::time::Duration;

const DEFAULT_POLL_INTERVAL: Duration = Duration::from_secs(1);
const DEFAULT_LEASE_DURATION: Duration = Duration::from_secs(30);
const DEFAULT_BATCH_SIZE: u32 = 64;
const DEFAULT_RELAY_CONCURRENCY: usize = 8;
const DEFAULT_MAX_ATTEMPTS: u32 = 8;
const DEFAULT_BASE_BACKOFF: Duration = Duration::from_millis(500);
const DEFAULT_MAX_BACKOFF: Duration = Duration::from_secs(60);
const DEFAULT_REPLAY_LIMIT: u32 = 500;

/// `[domain_events]` 配置段。
#[derive(Clone, Debug, Deserialize)]
#[non_exhaustive]
pub struct DomainEventsConfig {
    #[serde(default = "default_enabled")]
    pub enabled: bool,
    #[serde(default = "default_poll_interval", with = "kxed_duration")]
    pub poll_interval: Duration,
    #[serde(default = "default_lease_duration", with = "kxed_duration")]
    pub lease_duration: Duration,
    #[serde(default = "default_batch_size")]
    pub batch_size: u32,
    #[serde(default = "default_relay_concurrency")]
    pub relay_concurrency: usize,
    #[serde(default = "default_max_attempts")]
    pub max_attempts: u32,
    #[serde(default = "default_base_backoff", with = "kxed_duration")]
    pub base_backoff: Duration,
    #[serde(default = "default_max_backoff", with = "kxed_duration")]
    pub max_backoff: Duration,
    #[serde(default = "default_replay_limit")]
    pub default_replay_limit: u32,
    #[serde(default)]
    pub instance_id: Option<String>,
    /// 事件名到目标消费组与 Mesh peer 的路由表；`"*"` 表示匹配全部事件。
    #[serde(default)]
    pub routes: BTreeMap<String, Vec<DomainEventRoute>>,
}

impl Default for DomainEventsConfig {
    fn default() -> Self {
        Self {
            enabled: default_enabled(),
            poll_interval: default_poll_interval(),
            lease_duration: default_lease_duration(),
            batch_size: default_batch_size(),
            relay_concurrency: default_relay_concurrency(),
            max_attempts: default_max_attempts(),
            base_backoff: default_base_backoff(),
            max_backoff: default_max_backoff(),
            default_replay_limit: default_replay_limit(),
            instance_id: None,
            routes: BTreeMap::new(),
        }
    }
}

impl DomainEventsConfig {
    /// 转换为统一的 Outbox Relay 运行策略。
    pub fn relay_policy(&self) -> OutboxRelayPolicy {
        OutboxRelayPolicy::new(
            self.poll_interval,
            self.batch_size,
            self.max_attempts,
            self.lease_duration,
            BackoffSchedule::new(self.base_backoff, self.max_backoff),
        )
    }

    /// 计算第 `attempts` 次失败后的指数退避毫秒数（`attempts >= 1`）。
    pub fn backoff_ms(&self, attempts: u32) -> i64 {
        self.relay_policy().backoff_ms(attempts)
    }

    pub fn lease_duration_ms(&self) -> i64 {
        self.relay_policy().lease_duration_ms()
    }
}

impl ConfigSection for DomainEventsConfig {
    const NAMESPACE: &'static str = "domain_events";

    fn validate(&self) -> Result<(), ConfigError> {
        if self.batch_size == 0 {
            return Err(ConfigError::section(
                Self::NAMESPACE,
                "batch_size must be greater than 0",
            ));
        }
        if self.relay_concurrency == 0 {
            return Err(ConfigError::section(
                Self::NAMESPACE,
                "relay_concurrency must be greater than 0",
            ));
        }
        if self.max_attempts == 0 {
            return Err(ConfigError::section(
                Self::NAMESPACE,
                "max_attempts must be greater than 0",
            ));
        }
        if self.max_backoff.is_zero() {
            return Err(ConfigError::section(
                Self::NAMESPACE,
                "max_backoff must be greater than 0",
            ));
        }
        if self.base_backoff > self.max_backoff {
            return Err(ConfigError::section(
                Self::NAMESPACE,
                "base_backoff must not exceed max_backoff",
            ));
        }
        if self.lease_duration.is_zero() {
            return Err(ConfigError::section(
                Self::NAMESPACE,
                "lease_duration must be greater than 0",
            ));
        }
        if self.poll_interval.is_zero() {
            return Err(ConfigError::section(
                Self::NAMESPACE,
                "poll_interval must be greater than 0",
            ));
        }
        if self.default_replay_limit == 0 {
            return Err(ConfigError::section(
                Self::NAMESPACE,
                "default_replay_limit must be greater than 0",
            ));
        }
        for (event_name, targets) in &self.routes {
            if event_name.trim().is_empty() {
                return Err(ConfigError::section(
                    Self::NAMESPACE,
                    "routes event name key must not be empty",
                ));
            }
            for route in targets {
                if route.consumer_group.trim().is_empty() || route.target_peer.trim().is_empty() {
                    return Err(ConfigError::section(
                        Self::NAMESPACE,
                        "routes consumer_group and target_peer must not be empty",
                    ));
                }
            }
        }
        Ok(())
    }
}

kxed_core::config_section!(
    DomainEventsConfig,
    owners = [crate::domain_events::DomainEventsPlugin]
);

const fn default_enabled() -> bool {
    true
}

const fn default_poll_interval() -> Duration {
    DEFAULT_POLL_INTERVAL
}

const fn default_lease_duration() -> Duration {
    DEFAULT_LEASE_DURATION
}

const fn default_batch_size() -> u32 {
    DEFAULT_BATCH_SIZE
}

const fn default_relay_concurrency() -> usize {
    DEFAULT_RELAY_CONCURRENCY
}

const fn default_max_attempts() -> u32 {
    DEFAULT_MAX_ATTEMPTS
}

const fn default_base_backoff() -> Duration {
    DEFAULT_BASE_BACKOFF
}

const fn default_max_backoff() -> Duration {
    DEFAULT_MAX_BACKOFF
}

const fn default_replay_limit() -> u32 {
    DEFAULT_REPLAY_LIMIT
}
