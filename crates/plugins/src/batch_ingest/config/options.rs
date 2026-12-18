//! 单管道覆写选项 [`BatchPipelineOptions`] 及其与全局 [`BatchIngestConfig`] 的合并逻辑。

use super::{
    check_batch_ingest_config, BackpressurePolicy, BatchIngestBackendKind, BatchIngestConfig,
    DeadLetterPolicy,
};
use crate::batch_ingest::disk_spool::DiskSpoolOptions;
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

macro_rules! pipeline_overrides {
    ($($method:ident($arg:ident: $ty:ty) => $field:ident),+ $(,)?) => {
        $(
            #[must_use]
            pub fn $method(mut self, $arg: $ty) -> Self {
                self.$field = Some($arg);
                self
            }
        )+

        fn apply_overrides(&self, merged: &mut BatchIngestConfig) {
            $(
                if let Some(value) = self.$field {
                    merged.$field = value;
                }
            )+
        }
    };
}

impl BatchPipelineOptions {
    pub fn new() -> Self {
        Self::default()
    }

    pipeline_overrides! {
        with_backend(backend: BatchIngestBackendKind) => backend,
        with_max_batch_items(max_batch_items: usize) => max_batch_items,
        with_max_batch_bytes(max_batch_bytes: usize) => max_batch_bytes,
        with_flush_interval(flush_interval: Duration) => flush_interval,
        with_max_buffered_items(max_buffered_items: usize) => max_buffered_items,
        with_max_buffered_bytes(max_buffered_bytes: usize) => max_buffered_bytes,
        with_backpressure(backpressure: BackpressurePolicy) => backpressure,
        with_wait_timeout(wait_timeout: Duration) => wait_timeout,
        with_max_retries(max_retries: u32) => max_retries,
        with_initial_backoff(initial_backoff: Duration) => initial_backoff,
        with_max_backoff(max_backoff: Duration) => max_backoff,
        with_isolate_poisoned(isolate_poisoned: bool) => isolate_poisoned,
        with_dead_letter_policy(dead_letter_policy: DeadLetterPolicy) => dead_letter_policy,
        with_drain_timeout(drain_timeout: Duration) => drain_timeout,
        with_redis_stream_max_len(max_len: usize) => redis_stream_max_len,
        with_redis_claim_idle_timeout(timeout: Duration) => redis_claim_idle_timeout,
        with_redis_poll_interval(interval: Duration) => redis_poll_interval,
    }

    #[must_use]
    pub fn with_redis_consumer_group(mut self, group: impl Into<String>) -> Self {
        self.redis_consumer_group = Some(group.into());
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
        self.apply_overrides(&mut merged);
        if let Some(value) = &self.redis_consumer_group {
            merged.redis_consumer_group = value.clone();
        }
        check_batch_ingest_config(&merged)?;
        Ok(merged)
    }
}
