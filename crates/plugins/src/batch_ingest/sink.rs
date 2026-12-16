//! 协议无关的批写目标 [`BatchSink`]、死信接收器 [`BatchDeadLetterSink`]、持久化编解码器与管道规格声明。

use crate::batch_ingest::{BatchFlushError, BatchPipelineOptions};
use async_trait::async_trait;
use kxed_core::AppCtx;
use serde::de::DeserializeOwned;
use serde::Serialize;
use std::marker::PhantomData;
use std::sync::Arc;

/// 批写目标 [`BatchSink::flush_with_outcome`] 返回的按条回执状态。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BatchItemOutcome {
    /// 本条已写入或命中下游幂等去重，可以安全确认并销账。
    Accepted,
    /// 本条因瞬态原因未落盘，保留在缓冲中仅重试未成功条目。
    Retryable { message: String },
    /// 本条被下游业务拒收，立即转入死信而不再重复提交整批。
    Rejected { message: String },
}

/// 批写目标 [`BatchSink::flush_with_outcome`] 的批次结论。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BatchOutcome {
    /// 整批记录全部确认送达。
    AllAccepted,
    /// 按输入批次顺序一一对应的逐条回执；长度不足时尾部缺省条目按可重试保留。
    Partial(Vec<BatchItemOutcome>),
}

/// 业务实现的异步批写目标。
#[async_trait]
pub trait BatchSink<T: Send + 'static>: Send + Sync + 'static {
    /// 将一批攒好的记录异步写入数据库或下游系统。
    async fn flush(&self, ctx: &AppCtx, batch: Vec<T>) -> Result<(), BatchFlushError>;

    /// 带按条回执的批写入口；默认委托给 [`BatchSink::flush`] 并返回 [`BatchOutcome::AllAccepted`]。
    async fn flush_with_outcome(
        &self,
        ctx: &AppCtx,
        batch: Vec<T>,
    ) -> Result<BatchOutcome, BatchFlushError> {
        self.flush(ctx, batch).await?;
        Ok(BatchOutcome::AllAccepted)
    }

    /// 估算单条记录占用的内存字节数，用于 `max_batch_bytes` 与 `max_buffered_bytes` 水位控制。
    /// 含堆分配字段（如 `String` / `Vec` / `serde_json::Value`）的类型建议覆写此方法。
    fn estimate_bytes(&self, _item: &T) -> usize {
        std::mem::size_of::<T>().max(1)
    }
}

/// 记录进入死信的归因分类。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum DeadLetterKind {
    /// 经二分拆条隔离确认的损坏单条记录。
    Poisoned,
    /// 暂时性故障达到 `max_retries` 重试耗尽。
    RetriesExhausted,
    /// 下游返回不可恢复的永久错误。
    Fatal,
    /// 持久化缓冲（如 Redis Stream）中消息载荷损坏无法解码。
    Corrupted,
}

/// 交付给 [`BatchDeadLetterSink`] 的结构化死信原因。
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct DeadLetterReason {
    pub pipeline: String,
    pub kind: DeadLetterKind,
    pub message: String,
    pub attempts: u32,
    pub record_id: Option<String>,
}

impl DeadLetterReason {
    pub fn new(
        pipeline: impl Into<String>,
        kind: DeadLetterKind,
        message: impl Into<String>,
        attempts: u32,
    ) -> Self {
        Self {
            pipeline: pipeline.into(),
            kind,
            message: message.into(),
            attempts,
            record_id: None,
        }
    }

    #[must_use]
    pub fn with_record_id(mut self, record_id: impl Into<String>) -> Self {
        self.record_id = Some(record_id.into());
        self
    }
}

/// 可选死信接收器：整批重试耗尽或拆条隔离出坏记录时负责持久化、告警或落死信表，绝不静默丢弃。
/// 返回 `Ok(())` 后持久化后端才会执行 `XACK`；返回 `Err` 时保留消息待后续重试或接管。
#[async_trait]
pub trait BatchDeadLetterSink<T: Send + 'static>: Send + Sync + 'static {
    async fn record(&self, ctx: &AppCtx, item: T, reason: DeadLetterReason) -> Result<(), String>;
}

/// 持久化缓冲后端（如 Redis Stream）使用的记录编解码器。
pub trait BatchRecordCodec<T>: Send + Sync + 'static {
    fn encode(&self, item: &T) -> Result<String, String>;

    fn decode(&self, payload: &str) -> Result<T, String>;
}

/// 默认基于 `serde_json` 的记录编解码器。
#[derive(Debug)]
pub struct JsonRecordCodec<T>(PhantomData<fn() -> T>);

impl<T> Default for JsonRecordCodec<T> {
    fn default() -> Self {
        Self(PhantomData)
    }
}

impl<T> Clone for JsonRecordCodec<T> {
    fn clone(&self) -> Self {
        Self(PhantomData)
    }
}

impl<T> BatchRecordCodec<T> for JsonRecordCodec<T>
where
    T: Serialize + DeserializeOwned + Send + 'static,
{
    fn encode(&self, item: &T) -> Result<String, String> {
        serde_json::to_string(item).map_err(|error| error.to_string())
    }

    fn decode(&self, payload: &str) -> Result<T, String> {
        serde_json::from_str(payload).map_err(|error| error.to_string())
    }
}

/// 单条具名管道的完整装配规格（名称、批写目标、可选死信接收器、可选单管道配置与编解码器）。
pub struct BatchPipelineSpec<T: Clone + Send + 'static> {
    pub(crate) name: String,
    pub(crate) sink: Arc<dyn BatchSink<T>>,
    pub(crate) dead_letter: Option<Arc<dyn BatchDeadLetterSink<T>>>,
    pub(crate) options: BatchPipelineOptions,
    pub(crate) codec: Option<Arc<dyn BatchRecordCodec<T>>>,
}

impl<T: Clone + Send + 'static> BatchPipelineSpec<T> {
    pub fn new(name: impl Into<String>, sink: impl BatchSink<T>) -> Self {
        Self {
            name: name.into(),
            sink: Arc::new(sink),
            dead_letter: None,
            options: BatchPipelineOptions::default(),
            codec: None,
        }
    }

    #[must_use]
    pub fn with_dead_letter(mut self, dead_letter: impl BatchDeadLetterSink<T>) -> Self {
        self.dead_letter = Some(Arc::new(dead_letter));
        self
    }

    #[must_use]
    pub fn with_options(mut self, options: BatchPipelineOptions) -> Self {
        self.options = options;
        self
    }

    #[must_use]
    pub fn with_codec(mut self, codec: impl BatchRecordCodec<T>) -> Self {
        self.codec = Some(Arc::new(codec));
        self
    }

    /// 启用内置 JSON 编解码器，允许该管道在 `batch_ingest.backend = "redis"` 下通过 Redis Streams 持久化缓冲。
    #[must_use]
    pub fn with_json_codec(mut self) -> Self
    where
        T: Serialize + DeserializeOwned,
    {
        self.codec = Some(Arc::new(JsonRecordCodec::<T>::default()));
        self
    }
}
