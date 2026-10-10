use super::{RateLimitError, RateQuota};
use crate::shared_rate::emission_micros;
use fred::error::Error;
use fred::interfaces::LuaInterface;
use kxed_plugin_redis::RedisPool;
use std::time::Duration;
use tokio::sync::OnceCell;

const SCRIPT: &str = include_str!("../shared_rate/gcra.lua");
const KEY_PREFIX: &str = "kxed:security:rate:";

pub(super) struct SharedCounter {
    pool: RedisPool,
    script: OnceCell<String>,
    timeout: Duration,
}

impl SharedCounter {
    pub(super) fn new(pool: RedisPool, timeout: Duration) -> Self {
        Self {
            pool,
            script: OnceCell::new(),
            timeout,
        }
    }

    /// Redis 出错或超时按不可用拒绝，与 HTTP 层的 503 同一原则：放行会让每个进程各自不受限。
    pub(super) async fn check(&self, quota: &RateQuota, key: &str) -> Result<(), RateLimitError> {
        match tokio::time::timeout(self.timeout, self.wait_micros(quota, key)).await {
            Ok(Ok(0)) => Ok(()),
            Ok(Ok(wait)) => Err(RateLimitError::Limited {
                retry_after: Duration::from_micros(wait),
            }),
            Ok(Err(error)) => {
                tracing::debug!(
                    kind = error.kind().to_str(),
                    "handler rate limit check failed"
                );
                Err(RateLimitError::Unavailable)
            }
            Err(_) => Err(RateLimitError::Unavailable),
        }
    }

    /// 返回 0 表示放行，否则是需要等待的微秒数。
    async fn wait_micros(&self, quota: &RateQuota, key: &str) -> Result<u64, Error> {
        let keys = vec![counter_key(quota, key)];
        let emission = emission_micros(quota.emission());
        let args = vec![emission.to_string(), quota.burst().to_string()];
        let connection = self.pool.next_connected();
        let hash = self
            .script
            .get_or_try_init(|| connection.script_load::<String, _>(SCRIPT))
            .await?;
        match connection
            .evalsha(hash.clone(), keys.clone(), args.clone())
            .await
        {
            // NOSCRIPT 说明脚本没有执行，重新加载后重发不会重复扣减。
            Err(error) if error.details().starts_with("NOSCRIPT") => {
                connection.script_load::<String, _>(SCRIPT).await?;
                connection.evalsha(hash.clone(), keys, args).await
            }
            result => result,
        }
    }
}

/// key 摘要作 hash tag；`op:` 段与 HTTP 层的 `*` 和路径档分开。次数、周期与 burst 都进 key，与进程内按整个
/// `RateQuota` 区分计数器一致：发放间隔相同的两个 quota（每秒 1 次与每分钟 60 次）也各自计数。
fn counter_key(quota: &RateQuota, key: &str) -> String {
    let digest = blake3::hash(key.as_bytes()).to_hex();
    format!(
        "{KEY_PREFIX}{{key:{}}}:op:{}:{}/{}ns:{}",
        &digest[..16],
        quota.name(),
        quota.count(),
        quota.period().as_nanos(),
        quota.burst()
    )
}
