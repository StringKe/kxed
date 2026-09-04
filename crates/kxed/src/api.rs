/// framework 层供 `main` 使用的 Result。
/// 此类型有意不进入 `prelude`，以保留普通的 `Result<T, E>` 签名。
pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

/// `AppErr` 由 kxed-core 拥有，只依赖 kernel 的 plugin 也能返回同一个 HTTP 错误域。
pub use kxed_core::AppErr;

#[derive(Clone)]
pub struct JobCtx {
    runtime: Weak<Runtime>,
}

impl JobCtx {
    pub fn current() -> Self {
        Self {
            runtime: active_runtime_weak(),
        }
    }

    pub fn push<E: Event>(&self, uid: Uid, event: E) -> std::result::Result<(), Reject> {
        let runtime = self.runtime.upgrade().ok_or(Reject::Closed)?;
        push_with_runtime(&runtime, &uid, &event)
    }

    pub fn broadcast<E: Event>(&self, topic: &str, event: E) -> std::result::Result<(), Reject> {
        let runtime = self.runtime.upgrade().ok_or(Reject::Closed)?;
        broadcast_with_runtime(&runtime, topic, &event)
    }
}

use crate::{
    active_runtime_weak, broadcast_with_runtime, push_with_runtime, Event, Reject, Runtime, Uid,
};
use std::sync::Weak;
