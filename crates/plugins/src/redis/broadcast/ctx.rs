//! `AppCtx` 扩展方法：便捷获取默认装配的 [`BroadcastBus`](super::BroadcastBus)。

use super::BroadcastBus;
use kxed_core::{AppCtx, AppErr};
use std::sync::Arc;

/// 从任意持有 [`AppCtx`] 的上下文获取全副本广播总线句柄。
pub trait AppCtxBroadcast {
    /// 返回应用注册的 [`BroadcastBus`]（由 [`RedisPlugin`](crate::redis::RedisPlugin) 自动装配；未注册时返回 500 `state_not_registered`）。
    fn broadcast(&self) -> Result<Arc<BroadcastBus>, AppErr>;

    /// 返回已注册的 [`BroadcastBus`]，或在未注册 [`RedisPlugin`](crate::redis::RedisPlugin) 时自动按 `AppCtx` 构造降级总线。
    fn broadcast_or_local(&self) -> BroadcastBus;
}

impl<C: AsRef<AppCtx> + ?Sized> AppCtxBroadcast for C {
    #[track_caller]
    fn broadcast(&self) -> Result<Arc<BroadcastBus>, AppErr> {
        self.as_ref().require_state::<BroadcastBus>()
    }

    fn broadcast_or_local(&self) -> BroadcastBus {
        BroadcastBus::from_ctx(self.as_ref())
    }
}
