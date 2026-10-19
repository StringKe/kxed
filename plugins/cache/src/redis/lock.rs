//! 锁 key 是 `kxed:cache:<prefix>:lock:<key>`，不带 generation 与值头：`invalidate` 与 `invalidate_all` 不碰锁，
//! `PX` 只取锁自己的 `ttl`，不受 `time_to_idle` 截短。

use super::script::UNLOCK;
use super::{millis, px, RedisCache};
use crate::CacheError;
use kxed_plugin_redis::fred::prelude::{Expiration, KeysInterface, SetOptions};
use std::time::Duration;

impl RedisCache {
    /// `SET NX` 结局是 `Indeterminate` 时读回比对令牌；读回失败时返回读回的错误。
    pub(crate) async fn lock(
        &self,
        key: &str,
        owner: &str,
        ttl: Duration,
    ) -> Result<bool, CacheError> {
        let key = self.lock_key(key);
        let pool = &self.inner.pool;
        let expiration = Some(Expiration::PX(px(millis(ttl))));
        let written: Result<Option<String>, _> = pool
            .set(key.as_str(), owner, expiration, Some(SetOptions::NX), false)
            .await;
        match written.map_err(|error| self.unsettled(error)) {
            Ok(reply) => Ok(reply.is_some()),
            Err(CacheError::Indeterminate) => {
                let stored: Option<String> = pool
                    .get(key.as_str())
                    .await
                    .map_err(|error| self.unavailable(error))?;
                Ok(stored.as_deref() == Some(owner))
            }
            Err(error) => Err(error),
        }
    }

    pub(crate) async fn unlock(&self, key: &str, owner: &str) -> Result<bool, CacheError> {
        UNLOCK
            .delete_if_equal(&self.inner.pool, self.lock_key(key), owner)
            .await
            .map_err(|error| self.unavailable(error))
    }

    fn lock_key(&self, key: &str) -> String {
        format!("{}lock:{key}", self.inner.prefix)
    }
}
