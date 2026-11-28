use crate::redis::RedisPool;
use kxed_core::{AppCtx, AppErr};
use std::sync::Arc;

/// 从任意持有 [`AppCtx`] 的上下文获取 [`RedisPool`]；未注册 [`RedisPlugin`](crate::redis::RedisPlugin) 或 `redis.url` 为空时返回 500 `state_not_registered`。
pub trait AppCtxRedis {
    /// 返回应用注册的 [`RedisPool`] 连接池句柄。
    fn redis(&self) -> Result<Arc<RedisPool>, AppErr>;
}

impl<C: AsRef<AppCtx> + ?Sized> AppCtxRedis for C {
    #[track_caller]
    fn redis(&self) -> Result<Arc<RedisPool>, AppErr> {
        self.as_ref().require_state::<RedisPool>()
    }
}
