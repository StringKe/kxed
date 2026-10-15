use super::status::{emission_micros, status, RateStatus};
use super::{RateLimitError, RateQuota};
use fred::error::Error;
use fred::interfaces::{KeysInterface, LuaInterface};
use kxed_plugin_redis::RedisPool;
use std::future::Future;
use std::time::Duration;
use tokio::sync::OnceCell;

const SCRIPT: &str = include_str!("../shared_rate/quota.lua");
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

    /// `cost` 为 0 时只读，脚本不写入。
    pub(super) async fn hit(
        &self,
        quota: &RateQuota,
        key: &str,
        cost: u32,
    ) -> Result<RateStatus, RateLimitError> {
        let (wait, lead) = self.bounded(self.run(quota, key, i64::from(cost))).await?;
        if wait > 0 {
            return Err(RateLimitError::Limited {
                retry_after: Duration::from_micros(wait),
            });
        }
        Ok(status(quota, lead))
    }

    /// 读、回拨与写回在同一段脚本里完成，与同一 key 的并发扣减不交错。
    pub(super) async fn refund(
        &self,
        quota: &RateQuota,
        key: &str,
        count: u32,
    ) -> Result<RateStatus, RateLimitError> {
        let (_, lead) = self
            .bounded(self.run(quota, key, -i64::from(count)))
            .await?;
        Ok(status(quota, lead))
    }

    pub(super) async fn clear(&self, quota: &RateQuota, key: &str) -> Result<(), RateLimitError> {
        let connection = self.pool.next_connected();
        self.bounded(connection.del::<i64, _>(counter_key(quota, key)))
            .await
            .map(drop)
    }

    /// Redis 出错或超时按不可用拒绝，与 HTTP 层的 503 同一原则：放行会让每个进程各自不受限。
    async fn bounded<T>(
        &self,
        operation: impl Future<Output = Result<T, Error>>,
    ) -> Result<T, RateLimitError> {
        match tokio::time::timeout(self.timeout, operation).await {
            Ok(Ok(value)) => Ok(value),
            Ok(Err(error)) => {
                tracing::debug!(kind = error.kind().to_str(), "handler rate limit failed");
                Err(RateLimitError::Unavailable)
            }
            Err(_) => Err(RateLimitError::Unavailable),
        }
    }

    /// 返回（需要等待的微秒数, 理论到达时刻领先 Redis 当前时刻的微秒数）。
    async fn run(&self, quota: &RateQuota, key: &str, cost: i64) -> Result<(u64, u64), Error> {
        let keys = vec![counter_key(quota, key)];
        let emission = emission_micros(quota.emission());
        let args = vec![
            emission.to_string(),
            quota.burst().to_string(),
            cost.to_string(),
        ];
        let connection = self.pool.next_connected();
        let hash = self
            .script
            .get_or_try_init(|| connection.script_load::<String, _>(SCRIPT))
            .await?;
        match connection
            .evalsha(hash.clone(), keys.clone(), args.clone())
            .await
        {
            // NOSCRIPT 说明脚本没有执行；EVAL 按 key 的 slot 路由并把脚本缓存到该节点，Cluster 下 SCRIPT LOAD 只落到按脚本正文选出的节点。
            Err(error) if error.details().starts_with("NOSCRIPT") => {
                connection.eval(SCRIPT, keys, args).await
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
