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
const DEFAULT_CLEANUP_INTERVAL: Duration = Duration::from_secs(300);
const DEFAULT_CLEANUP_BATCH_SIZE: u32 = 1_000;
const DEFAULT_CLEANUP_MAX_BATCHES_PER_ROUND: u32 = 100;
const DEFAULT_CLEANUP_BATCH_INTERVAL: Duration = Duration::from_millis(100);
const DEFAULT_CLEANUP_LEASE_DURATION: Duration = Duration::from_secs(60);

/// `[domain_events.cleanup]` 领域事件三张表按期清理配置段。
#[derive(Clone, Debug, Deserialize)]
#[non_exhaustive]
pub struct DomainEventsCleanupConfig {
    /// 是否启用后台按期清理任务（默认关闭）。
    #[serde(default)]
    pub enabled: bool,
    /// 两轮清理扫描之间的周期间隔（默认 `5m`）。
    #[serde(default = "default_cleanup_interval", with = "kxed_duration")]
    pub interval: Duration,
    /// 单次删除批次最多删除的行数（默认 `1000`）。
    #[serde(default = "default_cleanup_batch_size")]
    pub batch_size: u32,
    /// 单轮清理最多连续执行的批次数上限（默认 `100`）。
    #[serde(default = "default_cleanup_max_batches_per_round")]
    pub max_batches_per_round: u32,
    /// 批与批之间的限速停顿间隔（用于首次大量积压清理时削峰，默认 `100ms`）。
    #[serde(default = "default_cleanup_batch_interval", with = "kxed_duration")]
    pub batch_interval: Duration,
    /// 多实例清理互斥租约时长（默认 `60s`）。
    #[serde(default = "default_cleanup_lease_duration", with = "kxed_duration")]
    pub lease_duration: Duration,
    /// 已发送 Outbox 记录的保留期（`None` 表示不清理 Outbox；只删 `status = 'sent'`，死信与未发送绝不删除）。
    #[serde(default, with = "kxed_duration")]
    pub outbox_retention: Option<Duration>,
    /// 已处理 Inbox 幂等记录的保留期（`None` 表示不清理 Inbox；须长于发布方最长重试与人工重放窗口）。
    #[serde(default, with = "kxed_duration")]
    pub inbox_retention: Option<Duration>,
    /// 长时间未更新的实体版本水位保留期（默认 `None` 不删，需由应用显式配置打开）。
    #[serde(default, with = "kxed_duration")]
    pub watermark_retention: Option<Duration>,
}

impl Default for DomainEventsCleanupConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            interval: default_cleanup_interval(),
            batch_size: default_cleanup_batch_size(),
            max_batches_per_round: default_cleanup_max_batches_per_round(),
            batch_interval: default_cleanup_batch_interval(),
            lease_duration: default_cleanup_lease_duration(),
            outbox_retention: None,
            inbox_retention: None,
            watermark_retention: None,
        }
    }
}

impl DomainEventsCleanupConfig {
    /// 是否至少配置了一张表的保留期。
    pub fn has_any_retention(&self) -> bool {
        self.outbox_retention.is_some()
            || self.inbox_retention.is_some()
            || self.watermark_retention.is_some()
    }

    pub fn lease_duration_ms(&self) -> i64 {
        kxed_utils::time::duration_ms_i64(self.lease_duration).max(1)
    }

    fn validate(&self, namespace: &'static str) -> Result<(), ConfigError> {
        if self.interval.is_zero() {
            return Err(ConfigError::section(
                namespace,
                "cleanup.interval must be greater than 0",
            ));
        }
        if self.batch_size == 0 {
            return Err(ConfigError::section(
                namespace,
                "cleanup.batch_size must be greater than 0",
            ));
        }
        if self.max_batches_per_round == 0 {
            return Err(ConfigError::section(
                namespace,
                "cleanup.max_batches_per_round must be greater than 0",
            ));
        }
        if self.lease_duration.is_zero() {
            return Err(ConfigError::section(
                namespace,
                "cleanup.lease_duration must be greater than 0",
            ));
        }
        for (name, retention) in [
            ("cleanup.outbox_retention", self.outbox_retention),
            ("cleanup.inbox_retention", self.inbox_retention),
            ("cleanup.watermark_retention", self.watermark_retention),
        ] {
            if retention.is_some_and(|d| d.is_zero()) {
                return Err(ConfigError::section(
                    namespace,
                    format!("{name} must be greater than 0"),
                ));
            }
        }
        Ok(())
    }
}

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
    /// 领域事件三张表（Outbox / Inbox / Watermark）按保留期分批限速清理配置。
    #[serde(default)]
    pub cleanup: DomainEventsCleanupConfig,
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
            cleanup: DomainEventsCleanupConfig::default(),
        }
    }
}

impl DomainEventsConfig {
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
        self.cleanup.validate(Self::NAMESPACE)?;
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

const fn default_cleanup_interval() -> Duration {
    DEFAULT_CLEANUP_INTERVAL
}

const fn default_cleanup_batch_size() -> u32 {
    DEFAULT_CLEANUP_BATCH_SIZE
}

const fn default_cleanup_max_batches_per_round() -> u32 {
    DEFAULT_CLEANUP_MAX_BATCHES_PER_ROUND
}

const fn default_cleanup_batch_interval() -> Duration {
    DEFAULT_CLEANUP_BATCH_INTERVAL
}

const fn default_cleanup_lease_duration() -> Duration {
    DEFAULT_CLEANUP_LEASE_DURATION
}
