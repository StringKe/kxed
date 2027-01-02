use super::status::{RateStatus, emission_micros, status, status_raw};
use super::{RateBudget, RateLimitError, RateQuota};
use crate::redis::RedisPool;
use crate::redis::escape_hash_tag;
use crate::redis::script::LuaScript;
use fred::error::Error;
use fred::interfaces::KeysInterface;
use kxed_utils::log_gate::WarnWindow;
use std::future::Future;
use std::pin::Pin;
use std::time::Duration;

static QUOTA_SCRIPT: LuaScript = LuaScript::from_source(include_str!("../shared_rate/quota.lua"));

pub(super) struct SharedCounter {
    pool: RedisPool,
    key_prefix: String,
    timeout: Duration,
    failures: WarnWindow,
}

impl SharedCounter {
    pub(super) fn new(pool: RedisPool, timeout: Duration, key_prefix: String) -> Self {
        Self {
            pool,
            key_prefix,
            timeout,
            failures: WarnWindow::default(),
        }
    }

    /// `cost` 为 0 时只读，脚本不写入。
    pub(super) async fn hit(
        &self,
        quota: &RateQuota,
        key: &str,
        cost: u32,
    ) -> Result<RateStatus, RateLimitError> {
        let (wait, lead) = self
            .bounded(Box::pin(self.run(quota, key, i64::from(cost))))
            .await?;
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
            .bounded(Box::pin(self.run(quota, key, -i64::from(count))))
            .await?;
        Ok(status(quota, lead))
    }

    pub(super) async fn clear(&self, quota: &RateQuota, key: &str) -> Result<(), RateLimitError> {
        let connection = self.pool.next_connected();
        let redis_key = counter_key(&self.key_prefix, quota, key);
        self.bounded(Box::pin(async move {
            connection.del::<i64, _>(redis_key).await
        }))
        .await
        .map(drop)
    }

    pub(super) async fn hit_dynamic(
        &self,
        scope: &str,
        key: &str,
        budget: RateBudget,
        cost: u32,
    ) -> Result<RateStatus, RateLimitError> {
        let redis_key = dynamic_counter_key(&self.key_prefix, scope, key);
        let (wait, lead) = self
            .bounded(Box::pin(self.run_raw(
                redis_key,
                budget.emission(),
                budget.burst(),
                i64::from(cost),
            )))
            .await?;
        if wait > 0 {
            return Err(RateLimitError::Limited {
                retry_after: Duration::from_micros(wait),
            });
        }
        Ok(status_raw(budget.emission(), budget.burst(), lead))
    }

    pub(super) async fn refund_dynamic(
        &self,
        scope: &str,
        key: &str,
        budget: RateBudget,
        count: u32,
    ) -> Result<RateStatus, RateLimitError> {
        let redis_key = dynamic_counter_key(&self.key_prefix, scope, key);
        let (_, lead) = self
            .bounded(Box::pin(self.run_raw(
                redis_key,
                budget.emission(),
                budget.burst(),
                -i64::from(count),
            )))
            .await?;
        Ok(status_raw(budget.emission(), budget.burst(), lead))
    }

    pub(super) async fn clear_dynamic(&self, scope: &str, key: &str) -> Result<(), RateLimitError> {
        let connection = self.pool.next_connected();
        let redis_key = dynamic_counter_key(&self.key_prefix, scope, key);
        self.bounded(Box::pin(async move {
            connection.del::<i64, _>(redis_key).await
        }))
        .await
        .map(drop)
    }

    /// Redis 出错或超时按不可用拒绝，与 HTTP 层的 503 同一原则：放行会让每个进程各自不受限。
    async fn bounded<T>(
        &self,
        operation: Pin<Box<dyn Future<Output = Result<T, Error>> + Send + '_>>,
    ) -> Result<T, RateLimitError> {
        match tokio::time::timeout(self.timeout, operation).await {
            Ok(Ok(value)) => Ok(value),
            Ok(Err(error)) => Err(self.unavailable(error.kind().to_str())),
            Err(_) => Err(self.unavailable("timeout")),
        }
    }

    /// 调用方只拿到 503，原因在这里说明；Redis 故障时每个请求都会走到，每分钟合并成一条。
    fn unavailable(&self, reason: &'static str) -> RateLimitError {
        if let Some(suppressed) = self.failures.admit() {
            tracing::warn!(
                target: "kxed::security",
                event = "rate_limiter_unavailable",
                reason,
                timeout_ms = self.timeout.as_millis() as u64,
                suppressed,
                "business rate limiter could not reach Redis; requests are refused with 503"
            );
        }
        RateLimitError::Unavailable
    }

    /// 返回（需要等待的微秒数, 理论到达时刻领先 Redis 当前时刻的微秒数）。
    async fn run(&self, quota: &RateQuota, key: &str, cost: i64) -> Result<(u64, u64), Error> {
        let redis_key = counter_key(&self.key_prefix, quota, key);
        self.run_raw(redis_key, quota.emission(), quota.burst(), cost)
            .await
    }

    async fn run_raw(
        &self,
        redis_key: String,
        emission: Duration,
        burst: u32,
        cost: i64,
    ) -> Result<(u64, u64), Error> {
        let keys = vec![redis_key];
        let emission = emission_micros(emission);
        let args = vec![emission.to_string(), burst.to_string(), cost.to_string()];
        let connection = self.pool.next_connected();
        QUOTA_SCRIPT.eval(connection, keys, args).await
    }
}

/// 动态配额计数键仅按 `scope` 与主体键 hash tag 隔离，允许同一主体动态调整配额并平滑延续在途消耗。
fn dynamic_counter_key(key_prefix: &str, scope: &str, key: &str) -> String {
    let digest = blake3::hash(key.as_bytes()).to_hex();
    format!(
        "{}{{key:{}}}:dyn:{scope}",
        escape_hash_tag(key_prefix),
        &digest[..16]
    )
}

/// 以主体键摘要作为 Cluster hash tag，并将配额名称、次数、周期与突发上限编码进键名以隔离不同配额计数器。
fn counter_key(key_prefix: &str, quota: &RateQuota, key: &str) -> String {
    let digest = blake3::hash(key.as_bytes()).to_hex();
    format!(
        "{}{{key:{}}}:op:{}:{}/{}ns:{}",
        escape_hash_tag(key_prefix),
        &digest[..16],
        quota.name(),
        quota.count(),
        quota.period().as_nanos(),
        quota.burst()
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::security::shared_rate::rate_key_prefix;
    use kxed_core::ConfigLoader;
    use kxed_core::crypto::AppConfig;

    /// 没有连上 Redis 的连接池：命令一直排队，等到期限。
    #[tokio::test]
    async fn an_unreachable_backend_is_reported_once_with_its_reason() {
        use crate::redis::fred::prelude::{Config, Pool};

        let pool = Pool::new(Config::default(), None, None, None, 1).unwrap();
        let limiter = SharedCounter::new(pool, Duration::from_millis(5), "test:".into());
        let (logs, _subscriber) = kxed_core::testing::CapturedLogs::install();
        let quota = RateQuota::new("login", 5, 5);
        for _ in 0..3 {
            assert_eq!(
                limiter.hit(&quota, "alice", 1).await,
                Err(RateLimitError::Unavailable)
            );
        }
        let warned = logs.containing("business rate limiter could not reach Redis");
        assert_eq!(warned.len(), 1, "{warned:?}");
        assert_eq!(warned[0]["level"], "WARN");
        assert_eq!(warned[0]["reason"], "timeout");
    }

    fn load_app(slug: Option<&str>) -> std::sync::Arc<AppConfig> {
        let mut loader = ConfigLoader::testing();
        if let Some(slug) = slug {
            loader = loader.with_override("app.slug", slug).unwrap();
        }
        loader.load().unwrap().config::<AppConfig>().unwrap()
    }

    #[test]
    fn counter_key_uses_app_slug_prefix_and_preserves_default() {
        let quota = RateQuota::new("login", 5, 5);
        let default_prefix = rate_key_prefix(&load_app(None));
        let alpha_prefix = rate_key_prefix(&load_app(Some("alpha_app")));
        let beta_prefix = rate_key_prefix(&load_app(Some("beta_app")));

        let default_key = counter_key(&default_prefix, &quota, "alice");
        let alpha_key = counter_key(&alpha_prefix, &quota, "alice");
        let beta_key = counter_key(&beta_prefix, &quota, "alice");

        assert!(default_key.starts_with("kxed:security:rate:{key:"));
        assert!(alpha_key.starts_with("alpha_app:security:rate:{key:"));
        assert!(beta_key.starts_with("beta_app:security:rate:{key:"));
        assert_ne!(alpha_key, beta_key);
        assert_ne!(alpha_key, default_key);
    }

    #[test]
    fn counter_and_dynamic_keys_escape_prefix_braces_and_align_subject_slot() {
        use crate::redis::fred::util::redis_keyslot;

        let quota = RateQuota::new("login", 5, 5);
        for prefix in [
            "{hijack}:security:rate:",
            "open{prefix:",
            "}close:rate:",
            "pct%7Btag%7D:",
        ] {
            let op_a = counter_key(prefix, &quota, "alice");
            let dyn_a = dynamic_counter_key(prefix, "login", "alice");
            let op_b = counter_key(prefix, &quota, "bob");
            assert_eq!(
                redis_keyslot(op_a.as_bytes()),
                redis_keyslot(dyn_a.as_bytes()),
                "prefix={prefix:?}"
            );
            assert!(op_a.contains("{key:"), "prefix={prefix:?} key={op_a:?}");
            assert!(
                !op_a.starts_with("{hijack}"),
                "prefix braces must be escaped"
            );
            assert_ne!(
                op_a.split('{').nth(1).and_then(|s| s.split('}').next()),
                op_b.split('{').nth(1).and_then(|s| s.split('}').next()),
                "distinct subjects must keep distinct hash tags under prefix={prefix:?}"
            );
        }
    }

    #[test]
    fn counter_key_isolates_distinct_prefixes_and_quotas_while_preserving_subject_slot() {
        use crate::proptest_support::run_cases;

        fn hash_tag(key: &str) -> Option<&str> {
            let start = key.find('{')? + 1;
            let end = key[start..].find('}')?;
            (end > 0).then_some(&key[start..start + end])
        }

        const QUOTA_NAMES: &[&str] = &["login", "api", "upload", "search", "webhook", "export"];
        run_cases(256, 0x4a7e_1501, |rng, seed| {
            let p1 = format!("{}:security:rate:", rng.ident(1, 10));
            let p2 = format!("{}:security:rate:", rng.ident(1, 10));
            let subject = rng.string_from(&['a', 'b', '0', ':', '{', '}', '%', '/'], 0, 20);
            let q1 = RateQuota::new(
                rng.choose(QUOTA_NAMES),
                rng.range(1, 50) as u32,
                rng.range(1, 50) as u32,
            );
            let q2 = RateQuota::new(
                rng.choose(QUOTA_NAMES),
                rng.range(1, 50) as u32,
                rng.range(1, 50) as u32,
            );

            let k1 = counter_key(&p1, &q1, &subject);
            let k2 = counter_key(&p2, &q1, &subject);
            let k3 = counter_key(&p1, &q2, &subject);

            // 同一主体无论配额如何变化，必须落在同一 Redis Cluster hash tag。
            assert_eq!(hash_tag(&k1), hash_tag(&k3), "seed={seed}");
            assert!(hash_tag(&k1).is_some(), "seed={seed}");

            if p1 != p2 {
                assert_ne!(
                    k1, k2,
                    "seed={seed} distinct app prefixes must isolate keys"
                );
            }
            if (q1.name(), q1.count(), q1.period(), q1.burst())
                != (q2.name(), q2.count(), q2.period(), q2.burst())
            {
                assert_ne!(k1, k3, "seed={seed} distinct quotas must isolate keys");
            }
        });
    }
}
