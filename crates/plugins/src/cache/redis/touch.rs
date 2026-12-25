use super::script::TOUCH;
use super::{Expire, RedisCache, millis, now_ms, px};
use crate::cache::CacheError;
use std::time::Duration;

impl RedisCache {
    /// 头里的绝对期限与服务端 `PX` 同时改为 `ttl`，`time_to_idle` 仍然生效；key 不存在、已到期或是计数时返回 `false`。
    pub(crate) async fn touch(&self, key: &str, ttl: Duration) -> Result<bool, CacheError> {
        let key = self.value_key(key).await?;
        let now = now_ms();
        let expire = Expire {
            live: Some(ttl),
            idle: self.inner.expire.idle,
        };
        let args = vec![
            now.to_string(),
            now.saturating_add(millis(ttl)).to_string(),
            px(expire.initial()).to_string(),
        ];
        TOUCH
            .run(&self.inner.pool, key, args)
            .await
            .map(|touched| touched == 1)
            .map_err(|error| self.unavailable(error))
    }
}
