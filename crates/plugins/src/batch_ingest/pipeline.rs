//! 强类型攒批提交句柄 [`BatchIngester<T>`] 与面向全局运行时的类型擦除管道抽象。

use crate::batch_ingest::disk_spool::DiskSpoolPipeline;
use crate::batch_ingest::memory_pipeline::MemoryPipeline;
use crate::batch_ingest::metrics::BatchIngestMetricsSnapshot;
#[cfg(feature = "batch-ingest-redis")]
use crate::batch_ingest::redis_buffer::RedisStreamPipeline;
use crate::batch_ingest::BatchIngestError;
use async_trait::async_trait;
use std::any::{type_name, Any};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;

/// 单个具名强类型管道的底层运行时枚举（内存有界缓冲、本地磁盘 Spool 或 Redis Streams）。
pub(crate) enum PipelineRuntime<T: Clone + Send + 'static> {
    Memory(MemoryPipeline<T>),
    DiskSpool(Box<DiskSpoolPipeline<T>>),
    #[cfg(feature = "batch-ingest-redis")]
    Redis(RedisStreamPipeline<T>),
}

impl<T: Clone + Send + 'static> PipelineRuntime<T> {
    pub(crate) fn name(&self) -> &str {
        match self {
            Self::Memory(pipeline) => pipeline.name(),
            Self::DiskSpool(pipeline) => pipeline.name(),
            #[cfg(feature = "batch-ingest-redis")]
            Self::Redis(pipeline) => pipeline.name(),
        }
    }

    pub(crate) fn drain_timeout(&self) -> Duration {
        match self {
            Self::Memory(pipeline) => pipeline.drain_timeout(),
            Self::DiskSpool(pipeline) => pipeline.drain_timeout(),
            #[cfg(feature = "batch-ingest-redis")]
            Self::Redis(pipeline) => pipeline.drain_timeout(),
        }
    }

    pub(crate) fn is_draining(&self) -> bool {
        match self {
            Self::Memory(pipeline) => pipeline.is_draining(),
            Self::DiskSpool(pipeline) => pipeline.is_draining(),
            #[cfg(feature = "batch-ingest-redis")]
            Self::Redis(pipeline) => pipeline.is_draining(),
        }
    }

    pub(crate) fn snapshot(&self) -> BatchIngestMetricsSnapshot {
        match self {
            Self::Memory(pipeline) => pipeline.snapshot(),
            Self::DiskSpool(pipeline) => pipeline.snapshot(),
            #[cfg(feature = "batch-ingest-redis")]
            Self::Redis(pipeline) => pipeline.snapshot(),
        }
    }

    pub(crate) fn try_enqueue_batch(&self, items: Vec<T>) -> Result<(), BatchIngestError> {
        match self {
            Self::Memory(pipeline) => pipeline.try_enqueue_batch(items),
            Self::DiskSpool(_) => Err(BatchIngestError::BackendUnavailable {
                pipeline: self.name().to_owned(),
                message: "disk spool backend requires async enqueue".to_owned(),
            }),
            #[cfg(feature = "batch-ingest-redis")]
            Self::Redis(_) => Err(BatchIngestError::BackendUnavailable {
                pipeline: self.name().to_owned(),
                message: "redis stream backend requires async enqueue".to_owned(),
            }),
        }
    }

    pub(crate) async fn enqueue_batch(
        &self,
        items: Vec<T>,
        deadline: Option<Instant>,
        cancellation: Option<CancellationToken>,
    ) -> Result<(), BatchIngestError> {
        match self {
            Self::Memory(pipeline) => pipeline.enqueue_batch(items, deadline, cancellation).await,
            Self::DiskSpool(pipeline) => {
                pipeline.enqueue_batch(items, deadline, cancellation).await
            }
            #[cfg(feature = "batch-ingest-redis")]
            Self::Redis(pipeline) => pipeline.enqueue_batch(items, deadline, cancellation).await,
        }
    }

    pub(crate) async fn flush(&self) -> Result<(), BatchIngestError> {
        match self {
            Self::Memory(pipeline) => pipeline.flush().await,
            Self::DiskSpool(pipeline) => pipeline.flush().await,
            #[cfg(feature = "batch-ingest-redis")]
            Self::Redis(pipeline) => pipeline.flush().await,
        }
    }

    pub(crate) fn begin_drain(&self) {
        match self {
            Self::Memory(pipeline) => pipeline.begin_drain(),
            Self::DiskSpool(pipeline) => pipeline.begin_drain(),
            #[cfg(feature = "batch-ingest-redis")]
            Self::Redis(pipeline) => pipeline.begin_drain(),
        }
    }

    pub(crate) async fn drain_by(&self, deadline: Instant) -> Result<(), BatchIngestError> {
        match self {
            Self::Memory(pipeline) => pipeline.drain_by(deadline).await,
            Self::DiskSpool(pipeline) => pipeline.drain_by(deadline).await,
            #[cfg(feature = "batch-ingest-redis")]
            Self::Redis(pipeline) => pipeline.drain_by(deadline).await,
        }
    }
}

/// 面向请求/任务处理器的强类型低锁攒批提交句柄，经 `ctx.batch_ingester::<T>(name)?` 获取。
pub struct BatchIngester<T: Clone + Send + 'static> {
    runtime: Arc<PipelineRuntime<T>>,
    deadline: Option<Instant>,
    cancellation: Option<CancellationToken>,
}

impl<T: Clone + Send + 'static> Clone for BatchIngester<T> {
    fn clone(&self) -> Self {
        Self {
            runtime: Arc::clone(&self.runtime),
            deadline: self.deadline,
            cancellation: self.cancellation.clone(),
        }
    }
}

impl<T: Clone + Send + 'static> BatchIngester<T> {
    pub(crate) fn new(
        runtime: Arc<PipelineRuntime<T>>,
        deadline: Option<Instant>,
        cancellation: Option<CancellationToken>,
    ) -> Self {
        Self {
            runtime,
            deadline,
            cancellation,
        }
    }

    /// 返回当前句柄绑定的管道名称。
    pub fn name(&self) -> &str {
        self.runtime.name()
    }

    /// 返回该管道是否已进入停机排空状态。
    pub fn is_draining(&self) -> bool {
        self.runtime.is_draining()
    }

    /// 返回该管道的实时缓冲水位与累计统计快照。
    pub fn snapshot(&self) -> BatchIngestMetricsSnapshot {
        self.runtime.snapshot()
    }

    /// 提交单条记录进入攒批缓冲区；在 `BackpressurePolicy::Wait` 下自动继承请求剩余期限与取消信号。
    pub async fn enqueue(&self, item: T) -> Result<(), BatchIngestError> {
        self.runtime
            .enqueue_batch(vec![item], self.deadline, self.cancellation.clone())
            .await
    }

    /// 提交单条记录并额外附加等待时长上限（与请求剩余期限取更早者）。
    pub async fn enqueue_for(&self, item: T, timeout: Duration) -> Result<(), BatchIngestError> {
        self.enqueue_by(item, Instant::now() + timeout).await
    }

    /// 提交单条记录并指定绝对截止时刻（与请求剩余期限取更早者）。
    pub async fn enqueue_by(&self, item: T, deadline: Instant) -> Result<(), BatchIngestError> {
        let effective = match self.deadline {
            Some(existing) => existing.min(deadline),
            None => deadline,
        };
        self.runtime
            .enqueue_batch(vec![item], Some(effective), self.cancellation.clone())
            .await
    }

    /// 原子提交多条记录进入攒批缓冲区。
    pub async fn enqueue_many(
        &self,
        items: impl IntoIterator<Item = T>,
    ) -> Result<(), BatchIngestError> {
        let batch: Vec<T> = items.into_iter().collect();
        self.runtime
            .enqueue_batch(batch, self.deadline, self.cancellation.clone())
            .await
    }

    /// 原子提交多条记录并附加等待时长上限。
    pub async fn enqueue_many_for(
        &self,
        items: impl IntoIterator<Item = T>,
        timeout: Duration,
    ) -> Result<(), BatchIngestError> {
        self.enqueue_many_by(items, Instant::now() + timeout).await
    }

    /// 原子提交多条记录并指定绝对截止时刻。
    pub async fn enqueue_many_by(
        &self,
        items: impl IntoIterator<Item = T>,
        deadline: Instant,
    ) -> Result<(), BatchIngestError> {
        let effective = match self.deadline {
            Some(existing) => existing.min(deadline),
            None => deadline,
        };
        let batch: Vec<T> = items.into_iter().collect();
        self.runtime
            .enqueue_batch(batch, Some(effective), self.cancellation.clone())
            .await
    }

    /// 非阻塞提交单条记录（仅适用于内存缓冲后端，队列满或停机时立即返回错误）。
    pub fn try_enqueue(&self, item: T) -> Result<(), BatchIngestError> {
        self.runtime.try_enqueue_batch(vec![item])
    }

    /// 非阻塞原子提交多条记录（仅适用于内存缓冲后端）。
    pub fn try_enqueue_many(
        &self,
        items: impl IntoIterator<Item = T>,
    ) -> Result<(), BatchIngestError> {
        let batch: Vec<T> = items.into_iter().collect();
        self.runtime.try_enqueue_batch(batch)
    }

    /// 立即触发一次刷批并等待此前已入队的全部记录完成落盘或进入死信。
    pub async fn flush(&self) -> Result<(), BatchIngestError> {
        self.runtime.flush().await
    }
}

/// 供 [`crate::batch_ingest::BatchIngestService`] 统一管理多类型具名管道的类型擦除接口。
#[async_trait]
pub(crate) trait ErasedPipeline: Send + Sync + 'static {
    fn item_type_name(&self) -> &'static str;

    fn drain_timeout(&self) -> Duration;

    fn snapshot(&self) -> BatchIngestMetricsSnapshot;

    fn begin_drain(&self);

    async fn drain_by(&self, deadline: Instant) -> Result<(), BatchIngestError>;

    fn as_any_arc(self: Arc<Self>) -> Arc<dyn Any + Send + Sync>;
}

#[async_trait]
impl<T: Clone + Send + 'static> ErasedPipeline for PipelineRuntime<T> {
    fn item_type_name(&self) -> &'static str {
        type_name::<T>()
    }

    fn drain_timeout(&self) -> Duration {
        PipelineRuntime::drain_timeout(self)
    }

    fn snapshot(&self) -> BatchIngestMetricsSnapshot {
        PipelineRuntime::snapshot(self)
    }

    fn begin_drain(&self) {
        PipelineRuntime::begin_drain(self);
    }

    async fn drain_by(&self, deadline: Instant) -> Result<(), BatchIngestError> {
        PipelineRuntime::drain_by(self, deadline).await
    }

    fn as_any_arc(self: Arc<Self>) -> Arc<dyn Any + Send + Sync> {
        self
    }
}
