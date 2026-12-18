//! `batch_ingest.*` 配置段，定义三触发刷批、有界背压、退避重试、停机排空与 Redis Streams 参数。

mod options;

pub use options::BatchPipelineOptions;

use crate::batch_ingest::BatchIngestPlugin;
use kxed_core::ConfigSection;
use serde::{Deserialize, Serialize};
use std::time::Duration;

pub const DEFAULT_MAX_BATCH_ITEMS: usize = 500;
pub const DEFAULT_MAX_BATCH_BYTES: usize = 1024 * 1024;
pub const DEFAULT_FLUSH_INTERVAL: Duration = Duration::from_millis(500);
pub const DEFAULT_MAX_BUFFERED_ITEMS: usize = 10_000;
pub const DEFAULT_MAX_BUFFERED_BYTES: usize = 32 * 1024 * 1024;
pub const DEFAULT_WAIT_TIMEOUT: Duration = Duration::from_secs(5);
pub const DEFAULT_MAX_RETRIES: u32 = 3;
pub const DEFAULT_INITIAL_BACKOFF: Duration = Duration::from_millis(100);
pub const DEFAULT_MAX_BACKOFF: Duration = Duration::from_secs(5);
pub const DEFAULT_DRAIN_TIMEOUT: Duration = Duration::from_secs(15);
pub const DEFAULT_REDIS_KEY_PREFIX: &str = "kxed:batch_ingest:";
pub const DEFAULT_REDIS_STREAM_MAX_LEN: usize = 100_000;
pub const DEFAULT_REDIS_CONSUMER_GROUP: &str = "kxed-batch-ingest";
pub const DEFAULT_REDIS_CLAIM_IDLE_TIMEOUT: Duration = Duration::from_secs(30);
pub const DEFAULT_REDIS_POLL_INTERVAL: Duration = Duration::from_millis(100);

const MAX_PIPELINE_NAME_BYTES: usize = 64;
const MAX_BATCH_ITEMS_LIMIT: usize = 100_000;
const MIN_BATCH_BYTES_LIMIT: usize = 64;
const MAX_BATCH_BYTES_LIMIT: usize = 256 * 1024 * 1024;
const MAX_BUFFERED_ITEMS_LIMIT: usize = 10_000_000;
const MIN_BUFFERED_BYTES_LIMIT: usize = 256;
const MAX_BUFFERED_BYTES_LIMIT: usize = 2 * 1024 * 1024 * 1024;
const MAX_RETRIES_LIMIT: u32 = 20;
const MAX_REDIS_PREFIX_BYTES: usize = 128;
const MAX_REDIS_STREAM_LIMIT: usize = 10_000_000;

/// 攒批缓冲后端类型。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BatchIngestBackendKind {
    /// 进程内有界内存缓冲（默认）；节点突然崩溃会丢失未落盘内存记录。
    #[default]
    Memory,
    /// 基于共享 Redis / Valkey Streams 的持久化缓冲，支持多实例崩溃接管（支持 `valkey` 别名）。
    #[serde(alias = "valkey")]
    Redis,
    /// 基于本地磁盘 Spool（group-commit JSONL 或 SQLite WAL）的持久化缓冲，适合边缘节点离线耐受。
    DiskSpool,
}

/// 有界缓冲队列满载时的背压策略。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BackpressurePolicy {
    /// 立即拒绝并返回 503 `batch_ingest_busy`，保护入口不 OOM。
    #[default]
    Reject,
    /// 等待缓冲区释放空间，受请求剩余期限、取消信号或 `wait_timeout` 约束。
    Wait,
}

/// 未配置 [`crate::batch_ingest::BatchDeadLetterSink`] 且出现不可恢复记录时的死信处置策略。
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeadLetterPolicy {
    /// 输出结构化告警日志并丢弃对应记录（默认，保持向后兼容）。
    #[default]
    LogAndDrop,
    /// 禁止无死信接收器时静默丢数：插件预检要求配置死信接收器，Redis 后端运行时拒绝 `XACK`。
    RequireSink,
}

/// `[batch_ingest]` 全局配置段。
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ConfigSection)]
#[serde(deny_unknown_fields)]
#[config(namespace = "batch_ingest", owners = [BatchIngestPlugin], check = check_batch_ingest_config)]
pub struct BatchIngestConfig {
    #[config(default = BatchIngestBackendKind::Memory)]
    pub backend: BatchIngestBackendKind,
    #[config(default = DEFAULT_MAX_BATCH_ITEMS)]
    pub max_batch_items: usize,
    #[config(default = DEFAULT_MAX_BATCH_BYTES)]
    pub max_batch_bytes: usize,
    #[serde(with = "kxed_duration")]
    #[config(default = DEFAULT_FLUSH_INTERVAL)]
    pub flush_interval: Duration,
    #[config(default = DEFAULT_MAX_BUFFERED_ITEMS)]
    pub max_buffered_items: usize,
    #[config(default = DEFAULT_MAX_BUFFERED_BYTES)]
    pub max_buffered_bytes: usize,
    #[config(default = BackpressurePolicy::Reject)]
    pub backpressure: BackpressurePolicy,
    #[serde(with = "kxed_duration")]
    #[config(default = DEFAULT_WAIT_TIMEOUT)]
    pub wait_timeout: Duration,
    #[config(default = DEFAULT_MAX_RETRIES)]
    pub max_retries: u32,
    #[serde(with = "kxed_duration")]
    #[config(default = DEFAULT_INITIAL_BACKOFF)]
    pub initial_backoff: Duration,
    #[serde(with = "kxed_duration")]
    #[config(default = DEFAULT_MAX_BACKOFF)]
    pub max_backoff: Duration,
    #[config(default = true)]
    pub isolate_poisoned: bool,
    #[config(default = DeadLetterPolicy::LogAndDrop)]
    pub dead_letter_policy: DeadLetterPolicy,
    #[serde(with = "kxed_duration")]
    #[config(default = DEFAULT_DRAIN_TIMEOUT)]
    pub drain_timeout: Duration,
    #[config(default = DEFAULT_REDIS_KEY_PREFIX.to_owned())]
    pub redis_key_prefix: String,
    #[config(default = DEFAULT_REDIS_STREAM_MAX_LEN)]
    pub redis_stream_max_len: usize,
    #[config(default = DEFAULT_REDIS_CONSUMER_GROUP.to_owned())]
    pub redis_consumer_group: String,
    #[serde(with = "kxed_duration")]
    #[config(default = DEFAULT_REDIS_CLAIM_IDLE_TIMEOUT)]
    pub redis_claim_idle_timeout: Duration,
    #[serde(with = "kxed_duration")]
    #[config(default = DEFAULT_REDIS_POLL_INTERVAL)]
    pub redis_poll_interval: Duration,
}

impl Default for BatchIngestConfig {
    fn default() -> Self {
        Self {
            backend: BatchIngestBackendKind::Memory,
            max_batch_items: DEFAULT_MAX_BATCH_ITEMS,
            max_batch_bytes: DEFAULT_MAX_BATCH_BYTES,
            flush_interval: DEFAULT_FLUSH_INTERVAL,
            max_buffered_items: DEFAULT_MAX_BUFFERED_ITEMS,
            max_buffered_bytes: DEFAULT_MAX_BUFFERED_BYTES,
            backpressure: BackpressurePolicy::Reject,
            wait_timeout: DEFAULT_WAIT_TIMEOUT,
            max_retries: DEFAULT_MAX_RETRIES,
            initial_backoff: DEFAULT_INITIAL_BACKOFF,
            max_backoff: DEFAULT_MAX_BACKOFF,
            isolate_poisoned: true,
            dead_letter_policy: DeadLetterPolicy::LogAndDrop,
            drain_timeout: DEFAULT_DRAIN_TIMEOUT,
            redis_key_prefix: DEFAULT_REDIS_KEY_PREFIX.to_owned(),
            redis_stream_max_len: DEFAULT_REDIS_STREAM_MAX_LEN,
            redis_consumer_group: DEFAULT_REDIS_CONSUMER_GROUP.to_owned(),
            redis_claim_idle_timeout: DEFAULT_REDIS_CLAIM_IDLE_TIMEOUT,
            redis_poll_interval: DEFAULT_REDIS_POLL_INTERVAL,
        }
    }
}

/// 校验管道名称符合 `1..=64` 位 `[a-z0-9_-]` 且以字母或数字开头。
pub fn validate_pipeline_name(name: &str) -> Result<(), String> {
    if name.is_empty() || name.len() > MAX_PIPELINE_NAME_BYTES {
        return Err(format!(
            "pipeline name must be 1..={MAX_PIPELINE_NAME_BYTES} bytes"
        ));
    }
    let bytes = name.as_bytes();
    if !bytes[0].is_ascii_lowercase() && !bytes[0].is_ascii_digit() {
        return Err(format!(
            "pipeline name `{name}` must start with a lowercase letter or digit"
        ));
    }
    if !bytes
        .iter()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-'))
    {
        return Err(format!(
            "pipeline name `{name}` may only contain lowercase letters, digits, `_` and `-`"
        ));
    }
    Ok(())
}

pub(crate) fn check_batch_ingest_config(config: &BatchIngestConfig) -> Result<(), String> {
    if !(1..=MAX_BATCH_ITEMS_LIMIT).contains(&config.max_batch_items) {
        return Err(format!(
            "max_batch_items must be between 1 and {MAX_BATCH_ITEMS_LIMIT}"
        ));
    }
    if !(MIN_BATCH_BYTES_LIMIT..=MAX_BATCH_BYTES_LIMIT).contains(&config.max_batch_bytes) {
        return Err(format!(
            "max_batch_bytes must be between {MIN_BATCH_BYTES_LIMIT} and {MAX_BATCH_BYTES_LIMIT}"
        ));
    }
    if !(Duration::from_millis(1)..=Duration::from_secs(300)).contains(&config.flush_interval) {
        return Err("flush_interval must be between 1ms and 5m".to_owned());
    }
    if !(1..=MAX_BUFFERED_ITEMS_LIMIT).contains(&config.max_buffered_items) {
        return Err(format!(
            "max_buffered_items must be between 1 and {MAX_BUFFERED_ITEMS_LIMIT}"
        ));
    }
    if config.max_buffered_items < config.max_batch_items {
        return Err(
            "max_buffered_items must be greater than or equal to max_batch_items".to_owned(),
        );
    }
    if !(MIN_BUFFERED_BYTES_LIMIT..=MAX_BUFFERED_BYTES_LIMIT).contains(&config.max_buffered_bytes) {
        return Err(format!("max_buffered_bytes must be between {MIN_BUFFERED_BYTES_LIMIT} and {MAX_BUFFERED_BYTES_LIMIT}"));
    }
    if config.max_buffered_bytes < config.max_batch_bytes {
        return Err(
            "max_buffered_bytes must be greater than or equal to max_batch_bytes".to_owned(),
        );
    }
    if !(Duration::from_millis(1)..=Duration::from_secs(300)).contains(&config.wait_timeout) {
        return Err("wait_timeout must be between 1ms and 5m".to_owned());
    }
    if config.max_retries > MAX_RETRIES_LIMIT {
        return Err(format!("max_retries must be <= {MAX_RETRIES_LIMIT}"));
    }
    if config.initial_backoff > Duration::from_secs(60) {
        return Err("initial_backoff must be <= 1m".to_owned());
    }
    if config.max_backoff < config.initial_backoff || config.max_backoff > Duration::from_secs(600)
    {
        return Err("max_backoff must be between initial_backoff and 10m".to_owned());
    }
    if !(Duration::from_millis(100)..=Duration::from_secs(600)).contains(&config.drain_timeout) {
        return Err("drain_timeout must be between 100ms and 10m".to_owned());
    }
    if config.redis_key_prefix.is_empty()
        || config.redis_key_prefix.len() > MAX_REDIS_PREFIX_BYTES
        || config.redis_key_prefix.chars().any(char::is_whitespace)
    {
        return Err(format!(
            "redis_key_prefix must be 1..={MAX_REDIS_PREFIX_BYTES} bytes without whitespace"
        ));
    }
    if !(1..=MAX_REDIS_STREAM_LIMIT).contains(&config.redis_stream_max_len) {
        return Err(format!(
            "redis_stream_max_len must be between 1 and {MAX_REDIS_STREAM_LIMIT}"
        ));
    }
    if config.redis_consumer_group.is_empty()
        || config.redis_consumer_group.len() > MAX_PIPELINE_NAME_BYTES
        || config.redis_consumer_group.chars().any(char::is_whitespace)
    {
        return Err(format!(
            "redis_consumer_group must be 1..={MAX_PIPELINE_NAME_BYTES} bytes without whitespace"
        ));
    }
    if !(Duration::from_millis(100)..=Duration::from_secs(3_600))
        .contains(&config.redis_claim_idle_timeout)
    {
        return Err("redis_claim_idle_timeout must be between 100ms and 1h".to_owned());
    }
    if !(Duration::from_millis(10)..=Duration::from_secs(30)).contains(&config.redis_poll_interval)
    {
        return Err("redis_poll_interval must be between 10ms and 30s".to_owned());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{
        validate_pipeline_name, BatchIngestConfig, BatchPipelineOptions, DeadLetterPolicy,
    };
    use kxed_core::ConfigLoader;

    #[test]
    fn loaded_defaults_match_default_batch_ingest_config() {
        let loaded = ConfigLoader::testing()
            .load()
            .unwrap()
            .config::<BatchIngestConfig>()
            .unwrap();
        assert_eq!(*loaded, BatchIngestConfig::default());
        assert_eq!(loaded.dead_letter_policy, DeadLetterPolicy::LogAndDrop);
    }

    #[test]
    fn pipeline_options_override_dead_letter_policy() {
        let base = BatchIngestConfig::default();
        let resolved = BatchPipelineOptions::new()
            .with_dead_letter_policy(DeadLetterPolicy::RequireSink)
            .resolve(&base)
            .unwrap();
        assert_eq!(resolved.dead_letter_policy, DeadLetterPolicy::RequireSink);
    }

    #[test]
    fn pipeline_builders_replace_only_the_requested_field() {
        use super::{BackpressurePolicy, BatchIngestBackendKind};
        use crate::batch_ingest::disk_spool::DiskSpoolOptions;
        use std::time::Duration;

        let base = BatchIngestConfig {
            redis_key_prefix: "tenant:".to_owned(),
            ..Default::default()
        };
        assert_eq!(BatchPipelineOptions::new().resolve(&base).unwrap(), base);
        macro_rules! check {
            ($method:ident, $field:ident, $value:expr) => {{
                let mut expected = base.clone();
                expected.$field = $value;
                assert_ne!(expected, base);
                let options = BatchPipelineOptions::new().$method($value);
                assert_eq!(options.resolve(&base).unwrap(), expected);
            }};
        }
        check!(with_backend, backend, BatchIngestBackendKind::Redis);
        check!(with_max_batch_items, max_batch_items, 17);
        check!(with_max_batch_bytes, max_batch_bytes, 512);
        check!(
            with_flush_interval,
            flush_interval,
            Duration::from_millis(13)
        );
        check!(with_max_buffered_items, max_buffered_items, 1024);
        check!(with_max_buffered_bytes, max_buffered_bytes, 2 << 20);
        check!(with_backpressure, backpressure, BackpressurePolicy::Wait);
        check!(with_wait_timeout, wait_timeout, Duration::from_secs(11));
        check!(with_max_retries, max_retries, 0);
        check!(
            with_initial_backoff,
            initial_backoff,
            Duration::from_millis(8)
        );
        check!(with_max_backoff, max_backoff, Duration::from_secs(4));
        check!(with_isolate_poisoned, isolate_poisoned, false);
        check!(
            with_dead_letter_policy,
            dead_letter_policy,
            DeadLetterPolicy::RequireSink
        );
        check!(with_drain_timeout, drain_timeout, Duration::from_secs(7));
        check!(with_redis_stream_max_len, redis_stream_max_len, 847);
        check!(
            with_redis_consumer_group,
            redis_consumer_group,
            "group-a".to_owned()
        );
        check!(
            with_redis_claim_idle_timeout,
            redis_claim_idle_timeout,
            Duration::from_secs(2)
        );
        check!(
            with_redis_poll_interval,
            redis_poll_interval,
            Duration::from_millis(43)
        );
        let disk = DiskSpoolOptions::new("spool");
        let options = BatchPipelineOptions::new().with_disk_spool(disk.clone());
        assert_eq!(
            options.resolve(&base).unwrap().backend,
            BatchIngestBackendKind::DiskSpool
        );
        assert_eq!(options.disk_spool, Some(disk));
        assert!(options
            .with_redis_consumer_group("bad name")
            .resolve(&base)
            .is_err());
    }

    #[test]
    fn pipeline_options_reject_buffer_smaller_than_batch() {
        let base = BatchIngestConfig::default();
        let bad = BatchPipelineOptions::new()
            .with_max_batch_items(200)
            .with_max_buffered_items(100);
        assert!(bad.resolve(&base).is_err());
    }

    #[test]
    fn backend_kind_accepts_valkey_alias() {
        use super::BatchIngestBackendKind;
        for (value, expected) in [
            ("memory", BatchIngestBackendKind::Memory),
            ("redis", BatchIngestBackendKind::Redis),
            ("valkey", BatchIngestBackendKind::Redis),
        ] {
            let loaded = ConfigLoader::testing()
                .with_override("batch_ingest.backend", value)
                .unwrap()
                .load()
                .unwrap()
                .config::<BatchIngestConfig>()
                .unwrap();
            assert_eq!(loaded.backend, expected, "value={value}");
        }
    }

    #[test]
    fn pipeline_name_validation_accepts_safe_slugs_and_rejects_invalid_ones() {
        assert!(validate_pipeline_name("events").is_ok());
        assert!(validate_pipeline_name("audit_log-1").is_ok());
        assert!(validate_pipeline_name("").is_err());
        assert!(validate_pipeline_name("Events").is_err());
        assert!(validate_pipeline_name("_leading").is_err());
        assert!(validate_pipeline_name("bad space").is_err());
    }
}
