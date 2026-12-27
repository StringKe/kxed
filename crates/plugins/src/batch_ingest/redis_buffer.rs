//! 多实例共享 Redis Streams 持久化缓冲适配器：单次原子批量入队、背压拒收、停机排空与跨节点崩溃接管。

use crate::batch_ingest::flush_engine::FlushEngine;
use crate::batch_ingest::metrics::{BatchIngestMetricsSnapshot, PipelineCounters};
use crate::batch_ingest::redis_enqueue::enqueue_entries_with_backpressure;
use crate::batch_ingest::redis_protocol::{
    FredStreamTransport, RedisStreamEnvelope, RedisStreamTransport, stream_key_for_pipeline,
};
use crate::batch_ingest::redis_worker::{fail_flush_waiters, run_redis_consumer};
use crate::batch_ingest::{
    BatchIngestConfig, BatchIngestError, BatchPipelineSpec, BatchRecordCodec, BatchSink,
};
use crate::redis::RedisPool;
use kxed_core::AppCtx;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::sync::{Mutex, Notify, oneshot};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

static CONSUMER_SEQ: AtomicU64 = AtomicU64::new(1);

pub(crate) struct RedisPipelineInner<T: Clone + Send + 'static> {
    pub(crate) pipeline: String,
    pub(crate) stream_key: String,
    pub(crate) group: String,
    pub(crate) consumer: String,
    pub(crate) config: BatchIngestConfig,
    pub(crate) transport: Arc<dyn RedisStreamTransport>,
    pub(crate) codec: Arc<dyn BatchRecordCodec<T>>,
    pub(crate) sink: Arc<dyn BatchSink<T>>,
    pub(crate) counters: Arc<PipelineCounters>,
    pub(crate) background_drain: Option<kxed_core::plugin::BackgroundDrain>,
    pub(crate) draining: AtomicBool,
    pub(crate) closed: AtomicBool,
    pub(crate) wake: Notify,
    pub(crate) flush_waiters:
        parking_lot::Mutex<Vec<oneshot::Sender<Result<(), BatchIngestError>>>>,
    pub(crate) drain_deadline: parking_lot::Mutex<Option<Instant>>,
}

impl<T: Clone + Send + 'static> RedisPipelineInner<T> {
    pub(crate) fn is_background_draining(&self) -> bool {
        self.background_drain
            .as_ref()
            .is_some_and(kxed_core::plugin::BackgroundDrain::is_draining)
    }
}

/// 基于共享 Redis Streams 的持久化攒批管道运行时，支持跨实例容灾与崩溃接管。
pub struct RedisStreamPipeline<T: Clone + Send + 'static> {
    inner: Arc<RedisPipelineInner<T>>,
    worker: Mutex<Option<JoinHandle<()>>>,
}

impl<T: Clone + Send + 'static> RedisStreamPipeline<T> {
    /// 使用 `RedisPlugin` 共享连接池启动 Redis Stream 攒批管道。
    pub fn spawn_with_pool(
        config: BatchIngestConfig,
        pool: RedisPool,
        spec: &BatchPipelineSpec<T>,
        ctx: AppCtx,
    ) -> Result<Self, BatchIngestError> {
        Self::spawn_with_transport(
            config,
            Arc::new(FredStreamTransport::new(pool)),
            None,
            spec,
            ctx,
        )
    }

    /// 使用自定义 [`RedisStreamTransport`] 与可选消费者名启动管道（适用于自定义桥接与确定性集成测试）。
    pub fn spawn_with_transport(
        config: BatchIngestConfig,
        transport: Arc<dyn RedisStreamTransport>,
        consumer_name: Option<String>,
        spec: &BatchPipelineSpec<T>,
        ctx: AppCtx,
    ) -> Result<Self, BatchIngestError> {
        let codec = spec
            .codec
            .clone()
            .ok_or_else(|| BatchIngestError::Serialization {
                pipeline: spec.name.clone(),
                message:
                    "redis backend requires a BatchRecordCodec; call with_json_codec or with_codec"
                        .to_owned(),
            })?;
        let stream_key = stream_key_for_pipeline(&config.redis_key_prefix, &spec.name);
        let group = config.redis_consumer_group.clone();
        let consumer = consumer_name.unwrap_or_else(default_consumer_name);
        let counters = Arc::new(PipelineCounters::new(&spec.name));
        let background_drain = ctx
            .state::<kxed_core::plugin::BackgroundDrain>()
            .map(|drain| (*drain).clone());
        let engine = FlushEngine::new(
            spec.name.clone(),
            Arc::clone(&spec.sink),
            spec.dead_letter.clone(),
            Arc::clone(&counters),
            config.clone(),
            ctx,
        );
        let inner = Arc::new(RedisPipelineInner {
            pipeline: spec.name.clone(),
            stream_key,
            group,
            consumer,
            config,
            transport,
            codec,
            sink: Arc::clone(&spec.sink),
            counters,
            background_drain,
            draining: AtomicBool::new(false),
            closed: AtomicBool::new(false),
            wake: Notify::new(),
            flush_waiters: parking_lot::Mutex::new(Vec::new()),
            drain_deadline: parking_lot::Mutex::new(None),
        });
        let handle = tokio::spawn(run_redis_consumer(Arc::clone(&inner), engine));
        Ok(Self {
            inner,
            worker: Mutex::new(Some(handle)),
        })
    }

    pub fn name(&self) -> &str {
        &self.inner.pipeline
    }

    pub fn stream_key(&self) -> &str {
        &self.inner.stream_key
    }

    pub fn consumer_name(&self) -> &str {
        &self.inner.consumer
    }

    pub fn drain_timeout(&self) -> Duration {
        self.inner.config.drain_timeout
    }

    pub fn is_draining(&self) -> bool {
        self.inner.draining.load(Ordering::Acquire)
    }

    pub fn snapshot(&self) -> BatchIngestMetricsSnapshot {
        self.inner.counters.snapshot()
    }

    /// 单次原子校验容量并批量写入 Redis Stream，停机时立即返 503 `batch_ingest_draining`。
    pub async fn enqueue_batch(
        &self,
        items: Vec<T>,
        deadline: Option<Instant>,
        cancellation: Option<CancellationToken>,
    ) -> Result<(), BatchIngestError> {
        if items.is_empty() {
            return Ok(());
        }
        self.check_accepting(items.len() as u64)?;
        let envelopes = self.encode_items(items)?;
        let add_items = envelopes.len();
        let entries: Vec<Vec<(String, String)>> = envelopes
            .iter()
            .map(RedisStreamEnvelope::to_fields)
            .collect();
        let fallback = Instant::now() + self.inner.config.wait_timeout;
        let wait_limit = deadline.map_or(fallback, |limit| limit.min(fallback));
        enqueue_entries_with_backpressure(&self.inner, &entries, wait_limit, cancellation.as_ref())
            .await?;
        self.inner
            .counters
            .record_enqueue("accepted", add_items as u64);
        self.inner.wake.notify_one();
        Ok(())
    }

    /// 触发消费组立刻拉取并冲刷当前已到达 Stream 的批次。
    pub async fn flush(&self) -> Result<(), BatchIngestError> {
        if self.inner.closed.load(Ordering::Acquire) {
            return Err(BatchIngestError::Closed {
                pipeline: self.inner.pipeline.clone(),
            });
        }
        let (tx, rx) = oneshot::channel();
        self.inner.flush_waiters.lock().push(tx);
        self.inner.wake.notify_one();
        rx.await.map_err(|_| BatchIngestError::Closed {
            pipeline: self.inner.pipeline.clone(),
        })?
    }

    pub fn begin_drain(&self) {
        self.inner.draining.store(true, Ordering::Release);
        self.inner.counters.set_draining(true);
        self.inner.wake.notify_one();
    }

    pub async fn drain_by(&self, deadline: Instant) -> Result<(), BatchIngestError> {
        self.begin_drain();
        *self.inner.drain_deadline.lock() = Some(deadline);
        self.inner.wake.notify_one();
        let Some(mut handle) = self.worker.lock().await.take() else {
            return Ok(());
        };
        tokio::select! {
            result = &mut handle => {
                if let Err(error) = result {
                    tracing::error!(pipeline = %self.inner.pipeline, error = %error, "redis batch ingest consumer terminated abnormally during drain");
                }
                Ok(())
            }
            () = tokio::time::sleep_until(tokio::time::Instant::from_std(deadline)) => {
                self.inner.closed.store(true, Ordering::Release);
                fail_flush_waiters(&self.inner);
                handle.abort();
                let _ = handle.await;
                Err(BatchIngestError::DeadlineExceeded {
                    pipeline: self.inner.pipeline.clone(),
                })
            }
        }
    }

    fn check_accepting(&self, count: u64) -> Result<(), BatchIngestError> {
        if self.inner.draining.load(Ordering::Acquire) {
            self.inner.counters.record_enqueue("draining", count);
            return Err(BatchIngestError::Draining {
                pipeline: self.inner.pipeline.clone(),
            });
        }
        if self.inner.closed.load(Ordering::Acquire) {
            self.inner.counters.record_enqueue("closed", count);
            return Err(BatchIngestError::Closed {
                pipeline: self.inner.pipeline.clone(),
            });
        }
        Ok(())
    }

    fn encode_items(&self, items: Vec<T>) -> Result<Vec<RedisStreamEnvelope>, BatchIngestError> {
        let mut total_bytes = 0_usize;
        let mut out = Vec::with_capacity(items.len());
        for item in items {
            let estimated_bytes = self.inner.sink.estimate_bytes(&item).max(1);
            let payload = self.inner.codec.encode(&item).map_err(|message| {
                self.inner.counters.record_enqueue("encode_failed", 1);
                BatchIngestError::Serialization {
                    pipeline: self.inner.pipeline.clone(),
                    message,
                }
            })?;
            let bytes = estimated_bytes.max(payload.len().max(1));
            total_bytes = total_bytes.saturating_add(bytes);
            out.push(RedisStreamEnvelope {
                payload,
                estimated_bytes: bytes,
            });
        }
        if out.len() > self.inner.config.max_buffered_items
            || total_bytes > self.inner.config.max_buffered_bytes
        {
            self.inner
                .counters
                .record_enqueue("too_large", out.len() as u64);
            return Err(BatchIngestError::PayloadTooLarge {
                pipeline: self.inner.pipeline.clone(),
                item_count: out.len(),
                item_bytes: total_bytes,
                max_buffered_items: self.inner.config.max_buffered_items,
                max_buffered_bytes: self.inner.config.max_buffered_bytes,
            });
        }
        Ok(out)
    }
}

fn default_consumer_name() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_nanos());
    let seq = CONSUMER_SEQ.fetch_add(1, Ordering::Relaxed);
    format!("node-{}-{nanos:x}-{seq}", std::process::id())
}
