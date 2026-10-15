use crate::RateLimiter;
use kxed_core::{AppCtx, AppErr};
use std::sync::Arc;

/// 从任何带 `AppCtx` 的上下文取 [`RateLimiter`]；没有安装 `SecurityPlugin` 时返回 500、code `state_not_registered`。
pub trait AppCtxRateLimiter {
    fn rate_limiter(&self) -> Result<Arc<RateLimiter>, AppErr>;
}

impl<C: AsRef<AppCtx> + ?Sized> AppCtxRateLimiter for C {
    #[track_caller]
    fn rate_limiter(&self) -> Result<Arc<RateLimiter>, AppErr> {
        self.as_ref().require_state::<RateLimiter>()
    }
}
