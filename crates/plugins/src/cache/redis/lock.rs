//! 互斥锁键为 `kxed:cache:<prefix>:lock:<key>`，与普通缓存值隔离，不受 `invalidate`、`invalidate_all` 与 `time_to_idle` 影响。

use super::script::{RENEW, UNLOCK};
use super::{millis, px, RedisCache};
use crate::cache::CacheError;
use crate::redis::fred::prelude::{Expiration, KeysInterface, SetOptions};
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

    pub(crate) async fn renew(
        &self,
        key: &str,
        owner: &str,
        ttl: Duration,
    ) -> Result<bool, CacheError> {
        let args = vec![owner.to_owned(), px(millis(ttl)).to_string()];
        RENEW
            .run(&self.inner.pool, self.lock_key(key), args)
            .await
            .map(|renewed| renewed == 1)
            .map_err(|error| self.unavailable(error))
    }

    fn lock_key(&self, key: &str) -> String {
        format!("{}lock:{key}", self.inner.prefix)
    }
}
