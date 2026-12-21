//! 轻量无反向依赖的插件事件总线 SPI：由 `EventPlugin` 与 `TaskPlugin` 在装配期联合注入 [`crate::plugin::AppState`]，
//! 统一覆盖本机、`every_process` 与持久化 `durable` 订阅者，自带因果链、防循环跳数上限与事务后 [`PendingEvents`] 派发。

mod bus;
mod envelope;
mod error;

#[cfg(test)]
mod tests;

pub use bus::{EventEmitFuture, EventEmitter, PendingEvents, PluginEventBus};
pub use envelope::{
    current_event_causation, within_event_causation, EventCausation, EventDeliveryMode,
    EventEnvelope, EventMeta, DEFAULT_MAX_EVENT_HOPS, MAX_ALLOWED_EVENT_HOPS,
};
pub use error::EventEmitError;
