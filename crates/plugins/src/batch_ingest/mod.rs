//! 协议无关的高吞吐通用攒批管道插件：三触发刷批、有界背压、指数退避重试、二分拆条隔离死信、停机有界排空与可选 Redis Streams 容灾缓冲。

pub mod config;
pub mod ctx;
pub mod disk_spool;
pub mod error;
mod factory;
mod flush_engine;
mod memory_pipeline;
pub mod metrics;
pub mod pipeline;
pub mod plugin;
#[cfg(feature = "batch-ingest-redis")]
#[cfg_attr(docsrs, doc(cfg(feature = "batch-ingest-redis")))]
pub mod redis_buffer;
#[cfg(feature = "batch-ingest-redis")]
mod redis_enqueue;
#[cfg(feature = "batch-ingest-redis")]
#[cfg_attr(docsrs, doc(cfg(feature = "batch-ingest-redis")))]
pub mod redis_protocol;
#[cfg(feature = "batch-ingest-redis")]
mod redis_worker;
#[cfg(feature = "batch-ingest-redis")]
mod redis_worker_flush;
pub mod service;
pub mod sink;

pub use config::{
    BackpressurePolicy, BatchIngestBackendKind, BatchIngestConfig, BatchPipelineOptions,
    DEFAULT_DRAIN_TIMEOUT, DEFAULT_FLUSH_INTERVAL, DEFAULT_INITIAL_BACKOFF, DEFAULT_MAX_BACKOFF,
    DEFAULT_MAX_BATCH_BYTES, DEFAULT_MAX_BATCH_ITEMS, DEFAULT_MAX_BUFFERED_BYTES,
    DEFAULT_MAX_BUFFERED_ITEMS, DEFAULT_MAX_RETRIES, DEFAULT_REDIS_CLAIM_IDLE_TIMEOUT,
    DEFAULT_REDIS_CONSUMER_GROUP, DEFAULT_REDIS_KEY_PREFIX, DEFAULT_REDIS_POLL_INTERVAL,
    DEFAULT_REDIS_STREAM_MAX_LEN, DEFAULT_WAIT_TIMEOUT, DeadLetterPolicy, validate_pipeline_name,
};
pub use ctx::AppCtxBatchIngest;
#[cfg(feature = "seaorm-sqlite")]
#[cfg_attr(docsrs, doc(cfg(feature = "seaorm-sqlite")))]
pub use disk_spool::SqliteDiskSpool;
pub use disk_spool::{
    BatchDeliveryMode, DiskSpoolMetricsSnapshot, DiskSpoolMode, DiskSpoolOptions,
    DiskSpoolPipeline, DiskSpoolRecord, JsonlDiskSpool, JsonlRecoveryReport,
};
pub use error::{BatchFlushError, BatchIngestError, batch_ingest_error_of};
pub use metrics::{
    BatchIngestMetricsSnapshot, METRIC_BUFFERED_BYTES, METRIC_BUFFERED_ITEMS,
    METRIC_DEAD_LETTER_TOTAL, METRIC_ENQUEUE_TOTAL, METRIC_FLUSH_DURATION_SECONDS,
    METRIC_FLUSH_TOTAL,
};
pub use pipeline::BatchIngester;
pub use plugin::{BatchIngestCapability, BatchIngestPlugin};
#[cfg(feature = "batch-ingest-redis")]
#[cfg_attr(docsrs, doc(cfg(feature = "batch-ingest-redis")))]
pub use redis_buffer::RedisStreamPipeline;
#[cfg(feature = "batch-ingest-redis")]
#[cfg_attr(docsrs, doc(cfg(feature = "batch-ingest-redis")))]
pub use redis_protocol::{
    FredStreamTransport, RedisAutoClaimReply, RedisBatchAddOutcome, RedisStreamEntry,
    RedisStreamEnvelope, RedisStreamTransport, is_busygroup_error, parse_xautoclaim_value,
    parse_xreadgroup_value, stream_key_for_pipeline,
};
pub use service::BatchIngestService;
pub use sink::{
    BatchDeadLetterSink, BatchItemOutcome, BatchOutcome, BatchPipelineSpec, BatchRecordCodec,
    BatchSink, DeadLetterKind, DeadLetterReason, JsonRecordCodec,
};
