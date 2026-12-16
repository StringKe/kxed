#[cfg(feature = "seaorm-sqlite")]
#[cfg_attr(docsrs, doc(cfg(feature = "seaorm-sqlite")))]
pub use kxed_plugins::batch_ingest::SqliteDiskSpool;
pub use kxed_plugins::batch_ingest::{
    batch_ingest_error_of, validate_pipeline_name, AppCtxBatchIngest, BackpressurePolicy,
    BatchDeadLetterSink, BatchDeliveryMode, BatchFlushError, BatchIngestBackendKind,
    BatchIngestCapability, BatchIngestConfig, BatchIngestError, BatchIngestMetricsSnapshot,
    BatchIngestPlugin, BatchIngestService, BatchIngester, BatchItemOutcome, BatchOutcome,
    BatchPipelineOptions, BatchPipelineSpec, BatchRecordCodec, BatchSink, DeadLetterKind,
    DeadLetterPolicy, DeadLetterReason, DiskSpoolMetricsSnapshot, DiskSpoolMode, DiskSpoolOptions,
    DiskSpoolPipeline, DiskSpoolRecord, JsonRecordCodec, JsonlDiskSpool, JsonlRecoveryReport,
    DEFAULT_DRAIN_TIMEOUT, DEFAULT_FLUSH_INTERVAL, DEFAULT_INITIAL_BACKOFF, DEFAULT_MAX_BACKOFF,
    DEFAULT_MAX_BATCH_BYTES, DEFAULT_MAX_BATCH_ITEMS, DEFAULT_MAX_BUFFERED_BYTES,
    DEFAULT_MAX_BUFFERED_ITEMS, DEFAULT_MAX_RETRIES, DEFAULT_REDIS_CLAIM_IDLE_TIMEOUT,
    DEFAULT_REDIS_CONSUMER_GROUP, DEFAULT_REDIS_KEY_PREFIX, DEFAULT_REDIS_POLL_INTERVAL,
    DEFAULT_REDIS_STREAM_MAX_LEN, DEFAULT_WAIT_TIMEOUT, METRIC_BUFFERED_BYTES,
    METRIC_BUFFERED_ITEMS, METRIC_DEAD_LETTER_TOTAL, METRIC_ENQUEUE_TOTAL,
    METRIC_FLUSH_DURATION_SECONDS, METRIC_FLUSH_TOTAL,
};
#[cfg(feature = "batch-ingest-redis")]
#[cfg_attr(docsrs, doc(cfg(feature = "batch-ingest-redis")))]
pub use kxed_plugins::batch_ingest::{
    is_busygroup_error, parse_xautoclaim_value, parse_xreadgroup_value, stream_key_for_pipeline,
    FredStreamTransport, RedisAutoClaimReply, RedisBatchAddOutcome, RedisStreamEntry,
    RedisStreamEnvelope, RedisStreamPipeline, RedisStreamTransport,
};
