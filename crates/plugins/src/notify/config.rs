//! `notify.*`：outbox relay 的批量、租约、轮询与重试参数，以及死信的保留期。站内信的读写没有可调项。

use crate::outbox::{BackoffSchedule, OutboxRelayPolicy};
use kxed_core::{ConfigError, ConfigSection};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::time::Duration;

pub const MAX_BATCH_SIZE: u32 = 1_000;
/// 每个收件人占一个并发槽：上限防止一轮把整批推送同时压到 Fabric 与连接写入面。
const MAX_DELIVERY_CONCURRENCY: u32 = 64;
const MAX_WAIT: Duration = Duration::from_secs(3_600);
const DAY: Duration = Duration::from_secs(86_400);

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct NotifyConfig {
    /// 一轮至多领取的待投递行数。
    pub batch_size: u32,
    /// 一轮里同时投递的收件人数；同一收件人的行在一个槽里按发送顺序逐条投递。
    pub delivery_concurrency: u32,
    /// 领取后独占的时长；超过它未结算的行由其他进程的 relay 接手。
    #[serde(with = "kxed_duration")]
    pub lease_duration: Duration,
    /// 空闲时的轮询间隔，也是重试退避的起点。
    #[serde(with = "kxed_duration")]
    pub poll_interval: Duration,
    #[serde(with = "kxed_duration")]
    pub max_backoff: Duration,
    /// 同一行的尝试次数上限，超过后移入死信。
    pub max_attempts: u32,
    /// 死信保留的时长，按移入死信的时刻计；到期后由 relay 分批删除。
    #[serde(with = "kxed_duration")]
    pub dead_letter_retention: Duration,
}

kxed_core::config_section!(NotifyConfig, owners = [crate::notify::NotifyPlugin]);

impl ConfigSection for NotifyConfig {
    const NAMESPACE: &'static str = "notify";

    fn defaults() -> Value {
        json!({
            "batch_size": 100,
            "delivery_concurrency": 8,
            "lease_duration": "30s",
            "poll_interval": "500ms",
            "max_backoff": "1m",
            "max_attempts": 10,
            "dead_letter_retention": "7d",
        })
    }

    fn validate(&self) -> Result<(), ConfigError> {
        let namespace = Self::NAMESPACE;
        let (batch, attempts) = (u64::from(self.batch_size), u64::from(self.max_attempts));
        ConfigError::ensure_range(namespace, "batch_size", batch, 1, u64::from(MAX_BATCH_SIZE))?;
        ConfigError::ensure_range(namespace, "max_attempts", attempts, 1, 1_000)?;
        ConfigError::ensure_range(
            namespace,
            "delivery_concurrency",
            u64::from(self.delivery_concurrency),
            1,
            u64::from(MAX_DELIVERY_CONCURRENCY),
        )?;
        let durations = [
            (
                "lease_duration",
                self.lease_duration,
                Duration::from_secs(1),
                MAX_WAIT,
            ),
            (
                "poll_interval",
                self.poll_interval,
                Duration::from_millis(10),
                Duration::from_secs(60),
            ),
            (
                "max_backoff",
                self.max_backoff,
                self.poll_interval,
                MAX_WAIT,
            ),
            (
                "dead_letter_retention",
                self.dead_letter_retention,
                Duration::from_secs(60),
                DAY * 365,
            ),
        ];
        for (name, value, min, max) in durations {
            ConfigError::ensure_duration_range(namespace, name, value, min, max)?;
        }
        if self.poll_interval >= self.lease_duration {
            return Err(ConfigError::Section {
                namespace,
                message: "poll_interval must be shorter than lease_duration".to_owned(),
            });
        }
        Ok(())
    }
}

/// 与 `ConfigSection::defaults` 同一组取值。
impl Default for NotifyConfig {
    fn default() -> Self {
        Self {
            batch_size: 100,
            delivery_concurrency: 8,
            lease_duration: Duration::from_secs(30),
            poll_interval: Duration::from_millis(500),
            max_backoff: Duration::from_secs(60),
            max_attempts: 10,
            dead_letter_retention: DAY * 7,
        }
    }
}

impl NotifyConfig {
    /// 转换为统一的 Outbox Relay 运行策略。
    pub fn relay_policy(&self) -> OutboxRelayPolicy {
        OutboxRelayPolicy::new(
            self.poll_interval,
            self.batch_size,
            self.max_attempts,
            self.lease_duration,
            BackoffSchedule::new(self.poll_interval, self.max_backoff),
        )
    }

    /// 第 `attempts` 次失败后的等待：从轮询间隔起指数翻倍，封顶 `max_backoff`。
    pub fn backoff(&self, attempts: u32) -> Duration {
        self.relay_policy().backoff(attempts)
    }

    /// 一轮领取可以用来投递的时长：四分之三租约，余下四分之一留作与接手者之间的间隔。
    pub(crate) fn round_budget(&self) -> Duration {
        self.relay_policy().round_budget()
    }
}

#[cfg(test)]
mod tests {
    use super::NotifyConfig;
    use kxed_core::ConfigLoader;
    use std::time::Duration;

    #[test]
    fn loaded_defaults_equal_the_default_value_and_backoff_is_capped() {
        let loaded = ConfigLoader::testing()
            .load()
            .unwrap()
            .config::<NotifyConfig>()
            .unwrap();
        assert_eq!(*loaded, NotifyConfig::default());
        assert_eq!(loaded.backoff(1), Duration::from_millis(500));
        assert_eq!(loaded.backoff(3), Duration::from_secs(2));
        assert_eq!(loaded.backoff(40), Duration::from_secs(60));
    }
}
