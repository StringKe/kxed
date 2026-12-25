//! `EventEmitter` SPI、`PluginEventBus` 注入句柄与事务提交后 `PendingEvents` 派发队列。

use super::envelope::{current_clock_ms, generate_event_id};
use super::{DEFAULT_MAX_EVENT_HOPS, EventEmitError, EventEnvelope, MAX_ALLOWED_EVENT_HOPS};
use crate::plugin::AppState;
use serde::Serialize;
use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

/// 对象安全的异步事件发射 future。
pub type EventEmitFuture<'a> =
    Pin<Box<dyn Future<Output = Result<(), EventEmitError>> + Send + 'a>>;

/// 底层事件发射 SPI：由 `kxed-runtime`（`EventPlugin` + 可选 `TaskPlugin`）联合实现并注入 [`PluginEventBus`]。
pub trait EventEmitter: Send + Sync + 'static {
    /// 发射单条事件信封。
    fn emit<'a>(&'a self, envelope: EventEnvelope) -> EventEmitFuture<'a>;

    /// 批量发射事件信封；默认按顺序逐条投递，实现方可覆写以支持批量持久化。
    fn emit_batch<'a>(&'a self, envelopes: Vec<EventEnvelope>) -> EventEmitFuture<'a> {
        Box::pin(async move {
            for envelope in envelopes {
                self.emit(envelope).await?;
            }
            Ok(())
        })
    }
}

/// 注入 [`AppState`] 的插件事件总线句柄：统一校验防循环跳数并转发至底层 [`EventEmitter`]。
#[non_exhaustive]
#[derive(Clone)]
pub struct PluginEventBus {
    emitter: Arc<dyn EventEmitter>,
    max_hops: u8,
}

impl PluginEventBus {
    /// 使用底层 [`EventEmitter`] 实现构造事件总线句柄。
    pub fn new(emitter: Arc<dyn EventEmitter>) -> Self {
        Self {
            emitter,
            max_hops: DEFAULT_MAX_EVENT_HOPS,
        }
    }

    /// 构造不执行实际投递的空事件总线（供未启用 `EventPlugin` 或单测场景使用）。
    pub fn noop() -> Self {
        Self::new(Arc::new(NoopEventEmitter))
    }

    /// 配置全局最大级联传播跳数（限制在 `1..=MAX_ALLOWED_EVENT_HOPS`）。
    #[must_use]
    pub fn with_max_hops(mut self, max_hops: u8) -> Self {
        self.max_hops = max_hops.clamp(1, MAX_ALLOWED_EVENT_HOPS);
        self
    }

    /// 返回当前生效的最大传播跳数上限。
    pub fn max_hops(&self) -> u8 {
        self.max_hops
    }

    /// 从 [`AppState`] 读取装配期注入的 [`PluginEventBus`]。
    pub fn from_state(state: &AppState) -> Option<Self> {
        state.get::<Self>().map(|bus| (*bus).clone())
    }

    /// 校验并发送单条事件信封；若 `event_id` 或 `occurred_at_ms` 为空会自动补齐。
    pub async fn emit_envelope(&self, mut envelope: EventEnvelope) -> Result<(), EventEmitError> {
        if envelope.meta.event_id.is_empty() {
            envelope.meta.event_id = generate_event_id();
        }
        if envelope.meta.occurred_at_ms == 0 {
            envelope.meta.occurred_at_ms = current_clock_ms();
        }
        envelope.validate(self.max_hops)?;
        self.emitter.emit(envelope).await
    }

    /// 序列化载荷并发送标准事件。
    pub async fn emit<T: Serialize>(
        &self,
        name: impl Into<String>,
        payload: &T,
    ) -> Result<(), EventEmitError> {
        let envelope = EventEnvelope::from_serializable(name, payload)?;
        self.emit_envelope(envelope).await
    }

    /// 发送 JSON 载荷标准事件。
    pub async fn emit_json(
        &self,
        name: impl Into<String>,
        payload: serde_json::Value,
    ) -> Result<(), EventEmitError> {
        let envelope = EventEnvelope::new(name, payload)?;
        self.emit_envelope(envelope).await
    }

    /// 将事务提交后收集的 [`PendingEvents`] 全部校验并批量派发，返回派发条数。
    pub async fn flush(&self, pending: PendingEvents) -> Result<usize, EventEmitError> {
        if pending.events.is_empty() {
            return Ok(0);
        }
        let mut prepared = Vec::with_capacity(pending.events.len());
        for mut envelope in pending.events {
            if envelope.meta.event_id.is_empty() {
                envelope.meta.event_id = generate_event_id();
            }
            if envelope.meta.occurred_at_ms == 0 {
                envelope.meta.occurred_at_ms = current_clock_ms();
            }
            envelope.validate(self.max_hops)?;
            prepared.push(envelope);
        }
        let count = prepared.len();
        self.emitter.emit_batch(prepared).await?;
        Ok(count)
    }
}

impl fmt::Debug for PluginEventBus {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("PluginEventBus")
            .field("max_hops", &self.max_hops)
            .finish()
    }
}

/// 外部数据库事务内暂存的待发事件队列：调用方在 `tx.commit().await?` 成功后调用 [`Self::dispatch`] 派发，
/// 若事务回滚则直接丢弃，杜绝脏事件与假触发。
#[non_exhaustive]
#[derive(Clone, Debug, Default)]
pub struct PendingEvents {
    events: Vec<EventEnvelope>,
}

impl PendingEvents {
    pub fn new() -> Self {
        Self::default()
    }

    /// 追加一条待提交后派发的事件信封。
    pub fn push(&mut self, envelope: EventEnvelope) {
        self.events.push(envelope);
    }

    /// 序列化并追加一条待提交后派发的事件。
    pub fn push_event<T: Serialize>(
        &mut self,
        name: impl Into<String>,
        payload: &T,
    ) -> Result<(), EventEmitError> {
        self.events
            .push(EventEnvelope::from_serializable(name, payload)?);
        Ok(())
    }

    /// 合并同一外部事务中其他子操作累积的待发事件。
    pub fn extend_from(&mut self, other: Self) {
        self.events.extend(other.events);
    }

    pub fn len(&self) -> usize {
        self.events.len()
    }

    pub fn is_empty(&self) -> bool {
        self.events.is_empty()
    }

    pub fn as_slice(&self) -> &[EventEnvelope] {
        &self.events
    }

    pub fn into_vec(self) -> Vec<EventEnvelope> {
        self.events
    }

    /// 在外部事务提交后通过 [`PluginEventBus`] 派发全部暂存事件，返回派发条数。
    pub async fn dispatch(self, bus: &PluginEventBus) -> Result<usize, EventEmitError> {
        bus.flush(self).await
    }

    /// 在外部事务提交后直接通过 [`EventEmitter`] 派发全部暂存事件，返回派发条数。
    pub async fn dispatch_via(self, emitter: &dyn EventEmitter) -> Result<usize, EventEmitError> {
        if self.events.is_empty() {
            return Ok(0);
        }
        for envelope in &self.events {
            envelope.validate(DEFAULT_MAX_EVENT_HOPS)?;
        }
        let count = self.events.len();
        emitter.emit_batch(self.events).await?;
        Ok(count)
    }
}

struct NoopEventEmitter;

impl EventEmitter for NoopEventEmitter {
    fn emit<'a>(&'a self, _envelope: EventEnvelope) -> EventEmitFuture<'a> {
        Box::pin(async { Ok(()) })
    }
}
