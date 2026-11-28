//! 比较并交换：值 key 携带代次，脚本跳过 9 字节头比较现存值；`expected` 为 `None` 时要求键不存在或为计数器。

use super::script::COMPARE_AND_SWAP;
use super::{now_ms, px, RedisCache};
use crate::cache::{CacheError, CacheValue};
use crate::redis::fred::types::Value;
use std::time::Duration;

impl RedisCache {
    pub(crate) async fn compare_and_swap(
        &self,
        key: &str,
        expected: Option<&[u8]>,
        value: &CacheValue,
        ttl: Duration,
    ) -> Result<bool, CacheError> {
        let key = self.value_key(key).await?;
        if value.len() > self.inner.max_value_bytes {
            return Err(CacheError::ValueTooLarge);
        }
        let mut expire = self.inner.expire;
        expire.live = Some(ttl);
        let stored = super::format::encode(expire.deadline(now_ms()), value);
        let args = Value::Array(vec![
            Value::from(expected.unwrap_or_default().to_vec().into_boxed_slice()),
            Value::from(stored.into_boxed_slice()),
            Value::from(px(expire.initial()).to_string()),
            Value::from(if expected.is_some() { "1" } else { "0" }.to_owned()),
        ]);
        COMPARE_AND_SWAP
            .run_bytes(&self.inner.pool, key, args)
            .await
            .map(|reply| reply == 1)
            .map_err(|error| self.unsettled(error))
    }
}
