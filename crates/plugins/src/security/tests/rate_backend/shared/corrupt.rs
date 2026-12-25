//! 计数 key 上被写入读不出数字的值（误写、其他类型）时，两段 GCRA 脚本按空 key 计数并覆盖写回，不返回脚本错误。

use super::super::try_login;
use super::{process, redis_url, unique};
use crate::redis::RedisPool;
use crate::redis::fred::prelude::{Expiration, KeysInterface, ListInterface};
use crate::security::{RateLimiter, RateQuota, SecurityMetrics, SecurityRejectReason};
use kxed_core::http::StatusCode;
use std::net::Ipv4Addr;
use std::time::{SystemTime, UNIX_EPOCH};

static QUOTA: RateQuota = RateQuota::per_minute("corrupt-counter", 3, 3);

/// README handler 限流表「后端」一行写明的计数 key：key 摘要作 hash tag，次数、周期与 burst 进 key。
fn counter_key(account: &str) -> String {
    let digest = blake3::hash(account.as_bytes()).to_hex();
    format!(
        "kxed:security:rate:{{key:{}}}:op:corrupt-counter:3/60000000000ns:3",
        &digest[..16]
    )
}

#[derive(Debug)]
enum Corrupt {
    Text(&'static str),
    List,
}

impl Corrupt {
    async fn write(&self, pool: &RedisPool, key: &str) {
        let _: i64 = pool.del(key).await.unwrap();
        match self {
            Self::Text(value) => {
                let _: () = pool
                    .set(key, *value, Some(Expiration::EX(60)), None, false)
                    .await
                    .unwrap();
            }
            Self::List => {
                let _: i64 = pool.rpush(key, "stale").await.unwrap();
                let _: bool = pool.expire(key, 60, None).await.unwrap();
            }
        }
    }
}

/// 覆盖写回后 key 上是理论到达时刻；全局档回满后约 1 毫秒就过期，读到不存在同样说明损坏值已被覆盖。
async fn overwritten(pool: &RedisPool, key: &str) {
    let stored: Option<String> = pool
        .get(key)
        .await
        .unwrap_or_else(|error| panic!("{key} was not overwritten: {error}"));
    if let Some(stored) = stored {
        assert!(
            stored.parse::<i64>().is_ok(),
            "{key} was not overwritten: {stored}"
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires KXED_TEST_REDIS_URL pointing to a dedicated Redis or Valkey"]
async fn shared_redis_counters_holding_other_values_count_as_empty_and_are_overwritten() {
    let mut running = process(&redis_url(), "2s").await;
    let pool = running.require_state::<RedisPool>().unwrap();
    let limiter = running.require_state::<RateLimiter>().unwrap();
    let metrics = running.require_state::<SecurityMetrics>().unwrap();
    let run = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .subsec_nanos()
        .to_be_bytes();
    let cases = [
        Corrupt::Text("not-a-number"),
        Corrupt::Text("inf"),
        Corrupt::Text("nan"),
        Corrupt::List,
    ];
    for (index, corrupt) in cases.iter().enumerate() {
        let account = unique("corrupt");
        let key = counter_key(&account);
        assert_eq!(
            limiter.hit(&QUOTA, &account, 1).await.unwrap().remaining(),
            2
        );
        let exists: i64 = pool.exists(key.as_str()).await.unwrap();
        assert_eq!(exists, 1, "the handler counter key is {key}");
        corrupt.write(&pool, &key).await;
        assert_eq!(
            limiter.peek(&QUOTA, &account).await.unwrap().remaining(),
            3,
            "{corrupt:?}"
        );
        assert_eq!(
            limiter.hit(&QUOTA, &account, 1).await.unwrap().remaining(),
            2
        );
        assert_eq!(limiter.peek(&QUOTA, &account).await.unwrap().remaining(), 2);
        overwritten(&pool, &key).await;

        let peer = Ipv4Addr::new(10, run[1], run[2], index as u8 + 1);
        let global = format!("kxed:security:rate:{{{peer}}}:*");
        corrupt.write(&pool, &global).await;
        let (status, _) =
            try_login(running.http().unwrap(), peer, &format!("{account}:right")).await;
        assert_eq!(status, StatusCode::OK, "{corrupt:?}");
        overwritten(&pool, &global).await;
    }
    assert_eq!(metrics.reject_total(SecurityRejectReason::RateBackend), 0);
    running.shutdown().await.unwrap();
}
