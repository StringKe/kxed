use crate::RedisPool;
use kxed_core::{AppCtx, AppErr};
use std::sync::Arc;

/// 从任何带 `AppCtx` 的上下文取 [`RedisPool`]；没有安装 `RedisPlugin` 或 `redis.url` 为空时返回与 `require_state` 相同的 500。
pub trait AppCtxRedis {
    fn redis(&self) -> Result<Arc<RedisPool>, AppErr>;
}

impl<C: AsRef<AppCtx> + ?Sized> AppCtxRedis for C {
    #[track_caller]
    fn redis(&self) -> Result<Arc<RedisPool>, AppErr> {
        self.as_ref().require_state::<RedisPool>()
    }
}
