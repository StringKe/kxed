use kxed_core::ConfigError;
use serde::Deserialize;
use serde_json::{json, Value};
use std::time::Duration;

pub const DEFAULT_BATCH_SIZE: u32 = 500;
pub const MAX_BATCH_SIZE: u32 = 5_000;
pub const DEFAULT_IMPORT_PAGE_SIZE: u32 = 500;
pub const MAX_IMPORT_PAGE_SIZE: u32 = 10_000;
const MAX_WAIT_MS: u64 = 3_600_000;

/// `search.sync` 配置段。时长以毫秒书写，与 `search.analytics.acquire_timeout_ms` 一致。
#[derive(Clone, Debug, Deserialize)]
pub struct SyncConfig {
    pub enabled: bool,
    pub batch_size: u32,
    pub lease_ms: u64,
    pub poll_interval_ms: u64,
    pub max_backoff_ms: u64,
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
    /// 第 `attempts` 次失败后的等待：从轮询间隔起指数翻倍，封顶 `max_backoff`。
    pub fn backoff(&self, attempts: u32) -> Duration {
        let exponent = attempts.saturating_sub(1).min(20);
        self.poll_interval
            .saturating_mul(1_u32 << exponent)
            .min(self.max_backoff)
    }

    /// 一轮领取可以向引擎提交的时长：四分之三租约，余下四分之一留作与接手者之间的间隔。
    pub fn round_budget(&self) -> Duration {
        self.lease - self.lease / 4
    }
}

impl SyncConfig {
    pub(crate) fn defaults() -> Value {
        let settings = SyncSettings::default();
        json!({
            "enabled": false,
            "batch_size": settings.batch_size,
            "lease_ms": settings.lease.as_millis() as u64,
            "poll_interval_ms": settings.poll_interval.as_millis() as u64,
            "max_backoff_ms": settings.max_backoff.as_millis() as u64,
            "max_attempts": settings.max_attempts,
            "import_page_size": settings.import_page_size,
        })
    }

    pub(crate) fn validate(&self, namespace: &'static str) -> Result<(), ConfigError> {
        let ranges = [
            (
                "sync.batch_size",
                u64::from(self.batch_size),
                1,
                u64::from(MAX_BATCH_SIZE),
            ),
            ("sync.lease_ms", self.lease_ms, 1_000, MAX_WAIT_MS),
            ("sync.poll_interval_ms", self.poll_interval_ms, 10, 60_000),
            (
                "sync.max_backoff_ms",
                self.max_backoff_ms,
                self.poll_interval_ms,
                MAX_WAIT_MS,
            ),
            ("sync.max_attempts", u64::from(self.max_attempts), 1, 1_000),
            (
                "sync.import_page_size",
                u64::from(self.import_page_size),
                1,
                u64::from(MAX_IMPORT_PAGE_SIZE),
            ),
        ];
        for (name, value, min, max) in ranges {
            ConfigError::ensure_range(namespace, name, value, min, max)?;
        }
        if self.poll_interval_ms >= self.lease_ms {
            return Err(ConfigError::Section {
                namespace,
                message: "sync.poll_interval_ms must be shorter than sync.lease_ms".to_owned(),
            });
        }
        Ok(())
    }

    pub fn settings(&self) -> SyncSettings {
        SyncSettings {
            batch_size: self.batch_size,
            lease: Duration::from_millis(self.lease_ms),
            poll_interval: Duration::from_millis(self.poll_interval_ms),
            max_backoff: Duration::from_millis(self.max_backoff_ms),
            max_attempts: self.max_attempts,
            import_page_size: self.import_page_size,
        }
    }
}
