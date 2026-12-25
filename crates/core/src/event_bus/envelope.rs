//! 事件信封、因果链传播上下文、防循环跳数上限与错误分类。

use super::EventEmitError;
use crate::audit::current_request_id;
use crate::execution::{ExecutionOrigin, execution_origin};
use serde::{Deserialize, Serialize};
use std::future::Future;
use std::time::UNIX_EPOCH;

/// 默认最大事件级联传播跳数：防止 A 事件触发 B 事件再反触发 A 造成循环放大。
pub const DEFAULT_MAX_EVENT_HOPS: u8 = 8;
/// 允许配置的最大传播跳数上限。
pub const MAX_ALLOWED_EVENT_HOPS: u8 = 32;

tokio::task_local! {
    static EVENT_CAUSATION: EventCausation;
}

/// 事件投递语义：缺省 [`Self::All`] 同时覆盖本机、集群广播与持久化 `durable` 订阅者。
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EventDeliveryMode {
    /// 投递至全部订阅者（本机、`every_process` 与持久化 `durable`）。
    #[default]
    All,
    /// 仅投递至当前进程内的内存订阅者。
    LocalOnly,
    /// 投递至本机与集群 `every_process` 订阅者，不写入持久任务。
    Broadcast,
}

/// 当前事件处理任务作用域内传递的因果链上下文。
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EventCausation {
    pub correlation_id: Option<String>,
    pub causation_id: String,
    pub hop_count: u8,
    pub max_hops: u8,
}

impl EventCausation {
    /// 基于正在消费的入站事件信封构造下游传播因果链。
    pub fn from_envelope(envelope: &EventEnvelope) -> Self {
        Self {
            correlation_id: envelope
                .meta
                .correlation_id
                .clone()
                .or_else(|| Some(envelope.meta.event_id.clone())),
            causation_id: envelope.meta.event_id.clone(),
            hop_count: envelope.meta.hop_count,
            max_hops: envelope.meta.effective_max_hops(),
        }
    }
}

/// 读取当前异步任务绑定的上游事件因果链；不在事件处理作用域内时返回 `None`。
pub fn current_event_causation() -> Option<EventCausation> {
    EVENT_CAUSATION.try_with(Clone::clone).ok()
}

/// 在给定事件因果链作用域内执行事件处理 future，自动为其触发的下游事件递增 `hop_count` 并延续 `correlation_id`。
pub async fn within_event_causation<F>(causation: EventCausation, future: F) -> F::Output
where
    F: Future,
{
    EVENT_CAUSATION.scope(causation, future).await
}

/// 事件信封的关联与防循环元数据（全部字段带 `#[serde(default)]` 保持持久化向前兼容）。
#[non_exhaustive]
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EventMeta {
    #[serde(default)]
    pub event_id: String,
    #[serde(default)]
    pub correlation_id: Option<String>,
    #[serde(default)]
    pub causation_id: Option<String>,
    #[serde(default)]
    pub hop_count: u8,
    #[serde(default)]
    pub max_hops: u8,
    #[serde(default)]
    pub occurred_at_ms: i64,
    #[serde(default)]
    pub tenant_id: Option<String>,
    #[serde(default)]
    pub actor_type: Option<String>,
    #[serde(default)]
    pub actor_id: Option<String>,
    #[serde(default)]
    pub delivery: EventDeliveryMode,
}

impl EventMeta {
    /// 创建带自动事件 ID、当前时钟与因果链继承的元数据。
    pub fn new() -> Self {
        let mut meta = Self {
            event_id: generate_event_id(),
            correlation_id: None,
            causation_id: None,
            hop_count: 0,
            max_hops: DEFAULT_MAX_EVENT_HOPS,
            occurred_at_ms: current_clock_ms(),
            tenant_id: None,
            actor_type: None,
            actor_id: None,
            delivery: EventDeliveryMode::All,
        };
        meta.inherit_ambient_context();
        meta
    }

    /// 生效的最大跳数上限（未显式设置时回退 [`DEFAULT_MAX_EVENT_HOPS`]）。
    pub fn effective_max_hops(&self) -> u8 {
        if self.max_hops == 0 {
            DEFAULT_MAX_EVENT_HOPS
        } else {
            self.max_hops.min(MAX_ALLOWED_EVENT_HOPS)
        }
    }

    #[must_use]
    pub fn with_event_id(mut self, event_id: impl Into<String>) -> Self {
        self.event_id = event_id.into();
        self
    }

    #[must_use]
    pub fn with_correlation_id(mut self, correlation_id: impl Into<String>) -> Self {
        self.correlation_id = Some(correlation_id.into());
        self
    }

    #[must_use]
    pub fn with_causation_id(mut self, causation_id: impl Into<String>) -> Self {
        self.causation_id = Some(causation_id.into());
        self
    }

    #[must_use]
    pub fn with_hop_count(mut self, hop_count: u8) -> Self {
        self.hop_count = hop_count;
        self
    }

    #[must_use]
    pub fn with_max_hops(mut self, max_hops: u8) -> Self {
        self.max_hops = max_hops.clamp(1, MAX_ALLOWED_EVENT_HOPS);
        self
    }

    #[must_use]
    pub fn with_occurred_at_ms(mut self, occurred_at_ms: i64) -> Self {
        self.occurred_at_ms = occurred_at_ms;
        self
    }

    #[must_use]
    pub fn with_tenant_id(mut self, tenant_id: impl Into<String>) -> Self {
        self.tenant_id = Some(tenant_id.into());
        self
    }

    #[must_use]
    pub fn with_actor(mut self, actor_type: impl Into<String>, actor_id: Option<String>) -> Self {
        self.actor_type = Some(actor_type.into());
        self.actor_id = actor_id;
        self
    }

    #[must_use]
    pub fn with_delivery(mut self, delivery: EventDeliveryMode) -> Self {
        self.delivery = delivery;
        self
    }

    /// 由当前事件派生下一跳元数据：继承 `correlation_id`、记录 `causation_id` 并校验跳数未超限。
    pub fn next_hop(
        &self,
        event_name: impl Into<String>,
        next_event_id: impl Into<String>,
    ) -> Result<Self, EventEmitError> {
        let max_hops = self.effective_max_hops();
        let next_hop = self.hop_count.saturating_add(1);
        if next_hop > max_hops {
            return Err(EventEmitError::HopLimitExceeded {
                event: event_name.into(),
                hop: next_hop,
                max_hops,
            });
        }
        Ok(Self {
            event_id: next_event_id.into(),
            correlation_id: self
                .correlation_id
                .clone()
                .or_else(|| (!self.event_id.is_empty()).then(|| self.event_id.clone())),
            causation_id: (!self.event_id.is_empty()).then(|| self.event_id.clone()),
            hop_count: next_hop,
            max_hops,
            occurred_at_ms: current_clock_ms(),
            tenant_id: self.tenant_id.clone(),
            actor_type: self.actor_type.clone(),
            actor_id: self.actor_id.clone(),
            delivery: self.delivery,
        })
    }

    fn inherit_ambient_context(&mut self) {
        if let Some(causation) = current_event_causation() {
            self.correlation_id = causation.correlation_id.or_else(current_request_id);
            self.causation_id = Some(causation.causation_id);
            self.hop_count = causation.hop_count.saturating_add(1);
            if causation.max_hops > 0 {
                self.max_hops = causation.max_hops.min(MAX_ALLOWED_EVENT_HOPS);
            }
            return;
        }
        if let Some(request_id) = current_request_id() {
            self.correlation_id = Some(request_id.clone());
            self.causation_id = Some(request_id);
        }
        if execution_origin() == ExecutionOrigin::EventHandler && self.hop_count == 0 {
            self.hop_count = 1;
        }
    }
}

/// 跨插件统一传递的脱敏事件信封。
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EventEnvelope {
    pub name: String,
    #[serde(default)]
    pub payload: serde_json::Value,
    #[serde(default)]
    pub meta: EventMeta,
}

impl EventEnvelope {
    /// 构造标准事件信封，自动补齐事件 ID、时钟与因果链。
    pub fn new(
        name: impl Into<String>,
        payload: serde_json::Value,
    ) -> Result<Self, EventEmitError> {
        let name = name.into();
        if name.trim().is_empty() {
            return Err(EventEmitError::EmptyName);
        }
        Ok(Self {
            name,
            payload,
            meta: EventMeta::new(),
        })
    }

    /// 将任意可序列化结构编码为 JSON 事件信封。
    pub fn from_serializable<T: Serialize>(
        name: impl Into<String>,
        payload: &T,
    ) -> Result<Self, EventEmitError> {
        let value = serde_json::to_value(payload)
            .map_err(|error| EventEmitError::EncodeFailed(error.to_string()))?;
        Self::new(name, value)
    }

    #[must_use]
    pub fn with_meta(mut self, meta: EventMeta) -> Self {
        self.meta = meta;
        self
    }

    #[must_use]
    pub fn with_correlation_id(mut self, correlation_id: impl Into<String>) -> Self {
        self.meta.correlation_id = Some(correlation_id.into());
        self
    }

    #[must_use]
    pub fn with_causation_id(mut self, causation_id: impl Into<String>) -> Self {
        self.meta.causation_id = Some(causation_id.into());
        self
    }

    #[must_use]
    pub fn with_delivery(mut self, delivery: EventDeliveryMode) -> Self {
        self.meta.delivery = delivery;
        self
    }

    #[must_use]
    pub fn with_tenant_id(mut self, tenant_id: impl Into<String>) -> Self {
        self.meta.tenant_id = Some(tenant_id.into());
        self
    }

    #[must_use]
    pub fn with_actor(mut self, actor_type: impl Into<String>, actor_id: Option<String>) -> Self {
        self.meta.actor_type = Some(actor_type.into());
        self.meta.actor_id = actor_id;
        self
    }

    /// 校验事件名非空且传播跳数未超过上限。
    pub fn validate(&self, bus_max_hops: u8) -> Result<(), EventEmitError> {
        if self.name.trim().is_empty() {
            return Err(EventEmitError::EmptyName);
        }
        let ceiling = self.meta.effective_max_hops().min(if bus_max_hops == 0 {
            DEFAULT_MAX_EVENT_HOPS
        } else {
            bus_max_hops.min(MAX_ALLOWED_EVENT_HOPS)
        });
        if self.meta.hop_count > ceiling {
            return Err(EventEmitError::HopLimitExceeded {
                event: self.name.clone(),
                hop: self.meta.hop_count,
                max_hops: ceiling,
            });
        }
        Ok(())
    }
}

pub(super) fn generate_event_id() -> String {
    let mut bytes = [0u8; 16];
    let _ = kxed_utils::crypto::fill_random_bytes(&mut bytes);
    // 按 RFC 4122 填充 UUID v4 版本与变体位，零额外 feature 依赖。
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    uuid::Uuid::from_bytes(bytes).hyphenated().to_string()
}

pub(super) fn current_clock_ms() -> i64 {
    crate::clock::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|elapsed| i64::try_from(elapsed.as_millis()).ok())
        .unwrap_or(0)
}
