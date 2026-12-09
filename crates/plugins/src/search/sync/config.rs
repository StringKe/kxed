use crate::search::config::duration_text;
use crate::outbox::{BackoffSchedule, OutboxRelayPolicy};
use kxed_core::ConfigError;
use serde::Deserialize;
use serde_json::{json, Value};
use std::time::Duration;

pub const DEFAULT_BATCH_SIZE: u32 = 500;
pub const MAX_BATCH_SIZE: u32 = 5_000;
pub const DEFAULT_IMPORT_PAGE_SIZE: u32 = 500;
pub const MAX_IMPORT_PAGE_SIZE: u32 = 10_000;
const MAX_WAIT: Duration = Duration::from_secs(3_600);

/// `search.sync` 配置段。
#[derive(Clone, Debug, Deserialize)]
#[non_exhaustive]
pub struct SyncConfig {
    pub enabled: bool,
    pub batch_size: u32,
    #[serde(with = "kxed_duration")]
    pub lease_duration: Duration,
    #[serde(with = "kxed_duration")]
    pub poll_interval: Duration,
    #[serde(with = "kxed_duration")]
    pub max_backoff: Duration,
    pub max_attempts: u32,
    pub import_page_size: u32,
}

/// relay、导入与重建使用的运行参数。测试与独立装配可以直接构造，不经配置校验。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SyncSettings {
    pub batch_size: u32,
    /// 领取后独占的时长；超过它未完成的行由其他 relay 接手。
    pub lease: Duration,
    /// 空闲时的轮询间隔，也是重试退避的起点。
    pub poll_interval: Duration,
    pub max_backoff: Duration,
    /// 同一变更的尝试次数上限，超过后移入 dead letter。
    pub max_attempts: u32,
    pub import_page_size: u32,
}

impl Default for SyncSettings {
    fn default() -> Self {
        Self {
            batch_size: DEFAULT_BATCH_SIZE,
            lease: Duration::from_secs(30),
            poll_interval: Duration::from_millis(500),
            max_backoff: Duration::from_secs(60),
            max_attempts: 10,
            import_page_size: DEFAULT_IMPORT_PAGE_SIZE,
        }
    }
}

impl SyncSettings {
    /// 转换为统一的 Outbox Relay 运行策略。
    pub fn relay_policy(&self) -> OutboxRelayPolicy {
        OutboxRelayPolicy::new(
            self.poll_interval,
            self.batch_size,
            self.max_attempts,
            self.lease,
            BackoffSchedule::new(self.poll_interval, self.max_backoff),
        )
    }

    /// 第 `attempts` 次失败后的等待：从轮询间隔起指数翻倍，封顶 `max_backoff`。
    pub fn backoff(&self, attempts: u32) -> Duration {
        self.relay_policy().backoff(attempts)
    }

    /// 一轮领取可以向引擎提交的时长：四分之三租约，余下四分之一留作与接手者之间的间隔。
    pub fn round_budget(&self) -> Duration {
        self.relay_policy().round_budget()
    }
}

impl SyncConfig {
    pub(crate) fn defaults() -> Value {
        let settings = SyncSettings::default();
        json!({
            "enabled": false,
            "batch_size": settings.batch_size,
            "lease_duration": duration_text(settings.lease),
            "poll_interval": duration_text(settings.poll_interval),
            "max_backoff": duration_text(settings.max_backoff),
            "max_attempts": settings.max_attempts,
            "import_page_size": settings.import_page_size,
        })
    }

    pub(crate) fn validate(&self, namespace: &'static str) -> Result<(), ConfigError> {
        let counts = [
            (
                "sync.batch_size",
                u64::from(self.batch_size),
                u64::from(MAX_BATCH_SIZE),
            ),
            ("sync.max_attempts", u64::from(self.max_attempts), 1_000),
            (
                "sync.import_page_size",
                u64::from(self.import_page_size),
                u64::from(MAX_IMPORT_PAGE_SIZE),
            ),
        ];
        for (name, value, max) in counts {
            ConfigError::ensure_range(namespace, name, value, 1, max)?;
        }
        let durations = [
            (
                "sync.lease_duration",
                self.lease_duration,
                Duration::from_secs(1),
                MAX_WAIT,
            ),
            (
                "sync.poll_interval",
                self.poll_interval,
                Duration::from_millis(10),
                Duration::from_secs(60),
            ),
            (
                "sync.max_backoff",
                self.max_backoff,
                self.poll_interval,
                MAX_WAIT,
            ),
        ];
        for (name, value, min, max) in durations {
            ConfigError::ensure_duration_range(namespace, name, value, min, max)?;
        }
        if self.poll_interval >= self.lease_duration {
            return Err(ConfigError::Section {
                namespace,
                message: "sync.poll_interval must be shorter than sync.lease_duration".to_owned(),
            });
        }
        Ok(())
    }

    pub fn settings(&self) -> SyncSettings {
        SyncSettings {
            batch_size: self.batch_size,
            lease: self.lease_duration,
            poll_interval: self.poll_interval,
            max_backoff: self.max_backoff,
            max_attempts: self.max_attempts,
            import_page_size: self.import_page_size,
        }
    }
}
