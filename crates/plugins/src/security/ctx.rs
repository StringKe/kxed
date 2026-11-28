use crate::security::RateLimiter;
use kxed_core::{AppCtx, AppErr};
use std::sync::Arc;

/// 从任意持有 [`AppCtx`] 的上下文中获取 [`crate::security::SecurityPlugin`] 发布的业务限流器；未注册插件时返回 500 `state_not_registered`。
pub trait AppCtxRateLimiter {
    /// 获取当前应用配置的 [`RateLimiter`] 实例。
    fn rate_limiter(&self) -> Result<Arc<RateLimiter>, AppErr>;
}

impl<C: AsRef<AppCtx> + ?Sized> AppCtxRateLimiter for C {
    #[track_caller]
    fn rate_limiter(&self) -> Result<Arc<RateLimiter>, AppErr> {
        self.as_ref().require_state::<RateLimiter>()
    }
}
