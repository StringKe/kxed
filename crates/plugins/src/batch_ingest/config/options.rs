//! 单管道覆写选项 [`BatchPipelineOptions`] 及其与全局 [`BatchIngestConfig`] 的合并逻辑。

use crate::batch_ingest::disk_spool::DiskSpoolOptions;
use super::{
    check_batch_ingest_config, BackpressurePolicy, BatchIngestBackendKind, BatchIngestConfig,
    DeadLetterPolicy,
};
use std::time::Duration;

/// 单条具名管道的覆写选项，未设置的字段继承 `[batch_ingest]` 全局配置。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct BatchPipelineOptions {
    pub backend: Option<BatchIngestBackendKind>,
    pub max_batch_items: Option<usize>,
    pub max_batch_bytes: Option<usize>,
    pub flush_interval: Option<Duration>,
    pub max_buffered_items: Option<usize>,
    pub max_buffered_bytes: Option<usize>,
    pub backpressure: Option<BackpressurePolicy>,
    pub wait_timeout: Option<Duration>,
    pub max_retries: Option<u32>,
    pub initial_backoff: Option<Duration>,
    pub max_backoff: Option<Duration>,
    pub isolate_poisoned: Option<bool>,
    pub dead_letter_policy: Option<DeadLetterPolicy>,
    pub drain_timeout: Option<Duration>,
    pub redis_stream_max_len: Option<usize>,
    pub redis_consumer_group: Option<String>,
    pub redis_claim_idle_timeout: Option<Duration>,
    pub redis_poll_interval: Option<Duration>,
    pub disk_spool: Option<DiskSpoolOptions>,
}

impl BatchPipelineOptions {
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn with_backend(mut self, backend: BatchIngestBackendKind) -> Self {
        self.backend = Some(backend);
        self
    }

    #[must_use]
    pub fn with_max_batch_items(mut self, max_batch_items: usize) -> Self {
        self.max_batch_items = Some(max_batch_items);
        self
    }

    #[must_use]
    pub fn with_max_batch_bytes(mut self, max_batch_bytes: usize) -> Self {
        self.max_batch_bytes = Some(max_batch_bytes);
        self
    }

    #[must_use]
    pub fn with_flush_interval(mut self, flush_interval: Duration) -> Self {
        self.flush_interval = Some(flush_interval);
        self
    }

    #[must_use]
    pub fn with_max_buffered_items(mut self, max_buffered_items: usize) -> Self {
        self.max_buffered_items = Some(max_buffered_items);
        self
    }

    #[must_use]
    pub fn with_max_buffered_bytes(mut self, max_buffered_bytes: usize) -> Self {
        self.max_buffered_bytes = Some(max_buffered_bytes);
        self
    }

    #[must_use]
    pub fn with_backpressure(mut self, backpressure: BackpressurePolicy) -> Self {
        self.backpressure = Some(backpressure);
        self
    }

    #[must_use]
    pub fn with_wait_timeout(mut self, wait_timeout: Duration) -> Self {
        self.wait_timeout = Some(wait_timeout);
        self
    }

    #[must_use]
    pub fn with_max_retries(mut self, max_retries: u32) -> Self {
        self.max_retries = Some(max_retries);
        self
    }

    #[must_use]
    pub fn with_initial_backoff(mut self, initial_backoff: Duration) -> Self {
        self.initial_backoff = Some(initial_backoff);
        self
    }

    #[must_use]
    pub fn with_max_backoff(mut self, max_backoff: Duration) -> Self {
        self.max_backoff = Some(max_backoff);
        self
    }

    #[must_use]
    pub fn with_isolate_poisoned(mut self, isolate_poisoned: bool) -> Self {
        self.isolate_poisoned = Some(isolate_poisoned);
        self
    }

    #[must_use]
    pub fn with_dead_letter_policy(mut self, dead_letter_policy: DeadLetterPolicy) -> Self {
        self.dead_letter_policy = Some(dead_letter_policy);
        self
    }

    #[must_use]
    pub fn with_drain_timeout(mut self, drain_timeout: Duration) -> Self {
        self.drain_timeout = Some(drain_timeout);
        self
    }

    #[must_use]
    pub fn with_redis_stream_max_len(mut self, max_len: usize) -> Self {
        self.redis_stream_max_len = Some(max_len);
        self
    }

    #[must_use]
    pub fn with_redis_consumer_group(mut self, group: impl Into<String>) -> Self {
        self.redis_consumer_group = Some(group.into());
        self
    }

    #[must_use]
    pub fn with_redis_claim_idle_timeout(mut self, timeout: Duration) -> Self {
        self.redis_claim_idle_timeout = Some(timeout);
        self
    }

    #[must_use]
    pub fn with_redis_poll_interval(mut self, interval: Duration) -> Self {
        self.redis_poll_interval = Some(interval);
        self
    }

    /// 指定本地磁盘 Spool 参数并将本管道后端切换为 [`BatchIngestBackendKind::DiskSpool`]。
    #[must_use]
    pub fn with_disk_spool(mut self, options: DiskSpoolOptions) -> Self {
        self.backend = Some(BatchIngestBackendKind::DiskSpool);
        self.disk_spool = Some(options);
        self
    }

    /// 合并全局配置与单管道覆写并执行合法性校验。
    pub(crate) fn resolve(&self, base: &BatchIngestConfig) -> Result<BatchIngestConfig, String> {
        let mut merged = base.clone();
        if let Some(value) = self.backend {
            merged.backend = value;
        }
        if let Some(value) = self.max_batch_items {
            merged.max_batch_items = value;
        }
        if let Some(value) = self.max_batch_bytes {
            merged.max_batch_bytes = value;
        }
        if let Some(value) = self.flush_interval {
            merged.flush_interval = value;
        }
        if let Some(value) = self.max_buffered_items {
            merged.max_buffered_items = value;
        }
        if let Some(value) = self.max_buffered_bytes {
            merged.max_buffered_bytes = value;
        }
        if let Some(value) = self.backpressure {
            merged.backpressure = value;
        }
        if let Some(value) = self.wait_timeout {
            merged.wait_timeout = value;
        }
        if let Some(value) = self.max_retries {
            merged.max_retries = value;
        }
        if let Some(value) = self.initial_backoff {
            merged.initial_backoff = value;
        }
        if let Some(value) = self.max_backoff {
            merged.max_backoff = value;
        }
        if let Some(value) = self.isolate_poisoned {
            merged.isolate_poisoned = value;
        }
        if let Some(value) = self.dead_letter_policy {
            merged.dead_letter_policy = value;
        }
        if let Some(value) = self.drain_timeout {
            merged.drain_timeout = value;
        }
        if let Some(value) = self.redis_stream_max_len {
            merged.redis_stream_max_len = value;
        }
        if let Some(value) = &self.redis_consumer_group {
            merged.redis_consumer_group = value.clone();
        }
        if let Some(value) = self.redis_claim_idle_timeout {
            merged.redis_claim_idle_timeout = value;
        }
        if let Some(value) = self.redis_poll_interval {
            merged.redis_poll_interval = value;
        }
        check_batch_ingest_config(&merged)?;
        Ok(merged)
    }
}
