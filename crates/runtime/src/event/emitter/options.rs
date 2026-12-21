use super::RuntimeEmitError;
use crate::event::codec::encode_event;
use crate::event::context::MAX_ALLOWED_EVENT_HOPS;
use crate::event::{Bytes, Event};

/// 统一事件发射投递模式，与 `kxed_core::event_bus::EventDeliveryMode` 一一对齐。
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum RuntimeDeliveryMode {
    /// 投递至全部订阅者（本机、`every_process` 与持久化 `durable`）。
    #[default]
    All,
    /// 仅投递至当前进程内订阅者，不跨节点广播且不写入持久任务。
    LocalOnly,
    /// 投递至本机与集群 `every_process` 订阅者，不写入持久任务。
    Broadcast,
}

/// 统一事件发射选项：携带幂等键、关联/因果追踪标识、投递模式以及可选单次跳数上限覆盖。
#[non_exhaustive]
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EmitOptions {
    pub idempotency_key: Option<String>,
    pub correlation_id: Option<String>,
    pub causation_id: Option<String>,
    pub max_hops: Option<u8>,
    pub delivery: RuntimeDeliveryMode,
}

impl EmitOptions {
    /// 创建默认发射选项。
    pub fn new() -> Self {
        Self::default()
    }

    /// 设置持久化订阅者的稳定幂等键。
    #[must_use]
    pub fn with_key(mut self, key: impl Into<String>) -> Self {
        self.idempotency_key = Some(key.into());
        self
    }

    /// 按需设置持久化订阅者的幂等键。
    #[must_use]
    pub fn with_maybe_key(mut self, key: Option<impl Into<String>>) -> Self {
        self.idempotency_key = key.map(Into::into);
        self
    }

    /// 设置事件链路关联标识。
    #[must_use]
    pub fn with_correlation_id(mut self, id: impl Into<String>) -> Self {
        self.correlation_id = Some(id.into());
        self
    }

    /// 设置触发本次发射的上游因果标识。
    #[must_use]
    pub fn with_causation_id(mut self, id: impl Into<String>) -> Self {
        self.causation_id = Some(id.into());
        self
    }

    /// 覆盖本次发射的防循环放大跳数上限（限制在 `1..=MAX_ALLOWED_EVENT_HOPS`）。
    #[must_use]
    pub fn with_max_hops(mut self, max_hops: u8) -> Self {
        self.max_hops = Some(max_hops.clamp(1, MAX_ALLOWED_EVENT_HOPS));
        self
    }

    /// 指定本次发射的投递模式（`All` / `LocalOnly` / `Broadcast`）。
    #[must_use]
    pub fn with_delivery(mut self, delivery: RuntimeDeliveryMode) -> Self {
        self.delivery = delivery;
        self
    }
}

/// 外部事务提交后待统一派发的单条预编码事件。
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingRuntimeEvent {
    pub name: &'static str,
    pub payload: Bytes,
    pub options: EmitOptions,
}

/// 外部事务内收集、提交后经 [`super::RuntimeEventEmitter::flush_pending`] 统一派发的事件队列。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PendingRuntimeEvents {
    events: Vec<PendingRuntimeEvent>,
}

impl PendingRuntimeEvents {
    /// 创建空的待派发事件队列。
    pub fn new() -> Self {
        Self::default()
    }

    /// 将类型化事件编码后追加到待派发队列，供事务提交后统一发射。
    pub fn push<E: Event>(
        &mut self,
        event: &E,
        options: EmitOptions,
    ) -> Result<(), RuntimeEmitError> {
        let payload =
            encode_event(event, crate::fabric::MAX_PAYLOAD).map_err(RuntimeEmitError::Encode)?;
        self.events.push(PendingRuntimeEvent {
            name: E::NAME,
            payload,
            options,
        });
        Ok(())
    }

    /// 将预编码载荷追加到待派发队列。
    pub fn push_raw(&mut self, name: &'static str, payload: Bytes, options: EmitOptions) {
        self.events.push(PendingRuntimeEvent {
            name,
            payload,
            options,
        });
    }

    /// 队列是否为空。
    pub fn is_empty(&self) -> bool {
        self.events.is_empty()
    }

    /// 当前待派发事件条数。
    pub fn len(&self) -> usize {
        self.events.len()
    }

    /// 消费队列并取出内部全部待派发事件。
    pub fn into_vec(self) -> Vec<PendingRuntimeEvent> {
        self.events
    }
}
