//! `#[on(E, durable)]` 的持久化投递：归口在 `kxed_runtime::event` 之下，复用 `crate::task` 存储承担至少一次执行、重试、死信与 `.within` 事务后派发。

mod emit;
mod error;
mod key;
pub(crate) mod publication;
#[cfg(test)]
mod publication_tests;
pub mod startup_scan;
mod task;
#[cfg(test)]
mod tests;

pub use emit::{AppCtxEvent, Emit};
pub use error::EmitError;
pub use task::DURABLE_EVENT_NAME;

/// 供框架集成测试访问内部投递与扫描原语（仅在 `testing` feature 开启时编译）。
#[cfg(feature = "testing")]
#[doc(hidden)]
pub mod testing_support {
    pub use super::key::{idempotency_key, keyed_event_id, next_event_id};
    pub use super::publication::{Prepared, prepare, submit_each, submit_together};
    pub use super::startup_scan::{Unresolved, in_flight, is_candidate, scan, unresolvable};
    pub use super::task::{
        AFTER_COMMIT, DURABLE_EVENT_NAME, DurableDeliveryError, DurableEventDelivery, FIELD_BYTES,
        clipped, deliver, input_limit,
    };
}

/// 默认 assembly 只在应用真的要用 Task 时打开存储：框架自带的投递 Task 不算，durable 订阅者算。
pub fn needs_task_storage(tasks: &crate::task::Tasks) -> bool {
    tasks
        .iter()
        .any(|declaration| declaration.name != DURABLE_EVENT_NAME)
        || crate::event::has_durable_subscribers()
}

/// 枚举当前 binary 中声明的 `#[on(E, durable)]` 订阅者标签，供启动预检拦截内存存储配置。
pub fn declared_durable_subscribers() -> Vec<String> {
    let mut subscribers: Vec<String> = inventory::iter::<crate::event::EventOn>
        .into_iter()
        .filter(|on| on.delivery == crate::event::OnDelivery::Durable)
        .map(|on| format!("{} ({})", on.handler, on.event))
        .collect();
    subscribers.sort();
    subscribers.dedup();
    subscribers
}
