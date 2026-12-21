//! 幂等与 Webhook 占坑共享的时钟与 RAII 占坑释放守卫。

use crate::cache::Cache;
use std::time::UNIX_EPOCH;

/// 返回当前应用时钟的 Unix 毫秒时间戳（兼容 `TestClock`）。
pub(crate) fn now_ms() -> u128 {
    kxed_core::clock::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| {
            kxed_utils::time::duration_ms_i64(elapsed).max(0) as u128
        })
}

/// 保证执行失败、panic 或 future 被取消丢弃时，仅释放自己写入的占坑标记（CAS `remove_if_equal`）。
pub(crate) struct InFlightGuard {
    cache: Cache,
    key: String,
    marker: Option<String>,
}

impl InFlightGuard {
    pub(crate) fn new(cache: Cache, key: String, marker: String) -> Self {
        Self {
            cache,
            key,
            marker: Some(marker),
        }
    }

    pub(crate) fn disarm(&mut self) {
        self.marker = None;
    }

    pub(crate) async fn release_now(&mut self) {
        if let Some(marker) = self.marker.take() {
            if let Err(error) = self.cache.remove_if_equal(&self.key, &marker).await {
                tracing::warn!(
                    key = %self.key,
                    %error,
                    "cache: failed to release in-flight marker; it will expire after ttl"
                );
            }
        }
    }
}

impl Drop for InFlightGuard {
    fn drop(&mut self) {
        let Some(marker) = self.marker.take() else {
            return;
        };
        let (cache, key) = (self.cache.clone(), std::mem::take(&mut self.key));
        match tokio::runtime::Handle::try_current() {
            Ok(runtime) => {
                runtime.spawn(async move {
                    if let Err(error) = cache.remove_if_equal(&key, &marker).await {
                        tracing::warn!(
                            key = %key,
                            %error,
                            "cache: dropped in-flight marker could not be released; it will expire after ttl"
                        );
                    }
                });
            }
            Err(_) => tracing::warn!(
                key = %key,
                "cache: dropped in-flight marker without tokio runtime; it will expire after ttl"
            ),
        }
    }
}
