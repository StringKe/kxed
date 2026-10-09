//! `#[on(E, durable)]` 的投递：每个 durable 订阅者一条持久 NormalTask（名字 `kxed.event.durable`），
//! 至少一次执行、重试与死信都由 Task 存储承担。

mod emit;
mod error;
mod key;
#[cfg(test)]
mod keyed_tests;
#[cfg(test)]
mod outcome_tests;
#[cfg(test)]
mod rename_tests;
#[cfg(test)]
mod resend_tests;
mod task;
#[cfg(test)]
mod tests;

pub use emit::{AppCtxDurableEvents, EmitDurable};
pub use error::EmitDurableError;
pub(crate) use task::DURABLE_EVENT_NAME;

/// 默认 assembly 只在应用真的要用 Task 时打开存储：框架自带的投递 Task 不算，durable 订阅者算。
pub(crate) fn needs_task_storage(tasks: &kxed_task::Tasks) -> bool {
    tasks
        .iter()
        .any(|declaration| declaration.identity != DURABLE_EVENT_NAME)
        || kxed_event::has_durable_subscribers()
}
