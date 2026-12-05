use super::{RateLimitError, RateLimiter, RateQuota, RateQuotaError};
use crate::security::SecurityPlugin;
use kxed_core::testing::PluginHarness;
use kxed_core::{AppErr, CallFailure, FailureClass, StatusCode};
use std::time::Duration;

fn quota(name: &'static str, burst: u32) -> RateQuota {
    RateQuota::new(name, 1, burst)
}

async fn spend(limiter: &RateLimiter, quota: &RateQuota, key: &str, times: u32) {
    for attempt in 0..times {
        assert_eq!(
            limiter.check(quota, key).await,
            Ok(()),
            "attempt {attempt} for {key}"
        );
    }
}

#[tokio::test]
async fn burst_is_admitted_and_the_next_call_waits() {
    let limiter = RateLimiter::process_local();
    let export = quota("export", 3);
    spend(&limiter, &export, "account-1", 3).await;
    match limiter.check(&export, "account-1").await {
        Err(RateLimitError::Limited { retry_after }) => {
            assert!(retry_after > Duration::ZERO);
            assert!(retry_after <= Duration::from_secs(1));
        }
        other => panic!("the call after the burst must be limited: {other:?}"),
    }
}

/// 每分钟、每小时的限额按周期补回：用完后要等的时间是周期量级，而不是每秒 1 次的下限。
#[tokio::test]
async fn minute_and_hour_quotas_refill_over_their_period() {
    let limiter = RateLimiter::process_local();
    const SMS: RateQuota = RateQuota::per_minute("sms", 1, 1);
    let sms = SMS;
    let login = RateQuota::per_hour("login", 5, 5);
    spend(&limiter, &sms, "phone-1", 1).await;
    spend(&limiter, &login, "phone-1", 5).await;
    for (quota, shortest) in [(&sms, 30), (&login, 600)] {
        match limiter.check(quota, "phone-1").await {
            Err(RateLimitError::Limited { retry_after }) => {
                assert!(
                    retry_after > Duration::from_secs(shortest),
                    "{retry_after:?}"
                );
            }
            other => panic!("{} must wait for its period: {other:?}", quota.name()),
        }
    }
    let per_second = RateQuota::new("sms", 1, 1);
    spend(&limiter, &per_second, "phone-1", 1).await;
}

/// 验证退回上限不超过 `burst`，且并发扣减与退回互不丢失状态。
async fn refund_contract(limiter: &RateLimiter, account: &str) {
    let login = RateQuota::per_minute("login", 1, 3);
    spend(limiter, &login, account, 3).await;
    let refunded = limiter.refund(&login, account, 1).await.unwrap();
    assert_eq!(refunded.remaining(), 1);
    spend(limiter, &login, account, 1).await;
    assert!(matches!(
        limiter.check(&login, account).await,
        Err(RateLimitError::Limited { .. })
    ));
    let untouched = format!("{account}-untouched");
    let full = limiter.refund(&login, &untouched, 10).await.unwrap();
    assert_eq!(full.remaining(), 3);
    assert_eq!(
        limiter
            .refund(&login, account, 10)
            .await
            .unwrap()
            .remaining(),
        3
    );

    const SOURCE: RateQuota = RateQuota::per_minute("source", 1, 100);
    const SPENT: u32 = 30;
    const KEPT: u32 = 10;
    limiter.hit(&SOURCE, account, SPENT).await.unwrap();
    let mut attempts = tokio::task::JoinSet::new();
    for attempt in 0..40 + KEPT {
        let limiter = limiter.clone();
        let account = account.to_owned();
        attempts.spawn(async move {
            limiter.check(&SOURCE, &account).await.unwrap();
            if attempt >= KEPT {
                limiter.refund(&SOURCE, &account, 1).await.unwrap();
            }
        });
    }
    attempts.join_all().await;
    let left = limiter.peek(&SOURCE, account).await.unwrap().remaining();
    assert_eq!(
        left,
        SOURCE.burst() - SPENT - KEPT,
        "every refunded attempt was given back once and every kept one stays counted"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn refunds_are_atomic_and_capped_at_the_burst() {
    refund_contract(&RateLimiter::process_local(), "account-1").await;
}

#[tokio::test]
async fn keys_and_quotas_count_separately() {
    let limiter = RateLimiter::process_local();
    let export = quota("export", 1);
    let sms = quota("sms", 1);
    spend(&limiter, &export, "account-1", 1).await;
    assert!(limiter.check(&export, "account-1").await.is_err());
    spend(&limiter, &export, "account-2", 1).await;
    spend(&limiter, &sms, "account-1", 1).await;
    let wider = RateQuota::new("export", 1, 2);
    spend(&limiter, &wider, "account-1", 2).await;
}

/// quota 名混入请求数据时计数器个数会无界增长，上限之外按不可用拒绝而不是继续分配。
#[tokio::test]
async fn distinct_quotas_are_bounded() {
    let limiter = RateLimiter::process_local();
    for index in 0..64 {
        let name = format!("operation-{index}");
        let quota = RateQuota::try_per(name, 1, Duration::from_secs(1), 1).unwrap();
        spend(&limiter, &quota, "account-1", 1).await;
    }
    let overflow = RateQuota::new("operation-64", 1, 1);
    assert_eq!(
        limiter.check(&overflow, "account-1").await,
        Err(RateLimitError::Unavailable)
    );
}

/// 计数表满时只拒绝新主体：已跟踪的 key 照常放行或限流，不会因为别人填满表而拿到 503。
#[test]
fn a_full_table_rejects_only_new_keys() {
    let limiters = super::process::Limiters::with_capacity(4);
    let export = quota("export", 2);
    for index in 0..4 {
        assert_eq!(limiters.check(&export, &format!("account-{index}")), Ok(()));
    }
    assert_eq!(limiters.check(&export, "account-0"), Ok(()));
    assert!(matches!(
        limiters.check(&export, "account-0"),
        Err(RateLimitError::Limited { .. })
    ));
    assert_eq!(limiters.check(&export, "account-1"), Ok(()));
    assert_eq!(
        limiters.check(&export, "intruder"),
        Err(RateLimitError::Unavailable)
    );
}

/// 满表回收按间隔节流：首次满表立即清理已恢复满额的键，同一间隔内再次满表直接拒绝。
#[tokio::test]
async fn full_table_sweeps_are_throttled() {
    let limiters = super::process::Limiters::with_capacity(1);
    let fast = RateQuota::new("fast", 1_000, 1);
    assert_eq!(limiters.check(&fast, "first"), Ok(()));
    tokio::time::sleep(Duration::from_millis(20)).await;
    assert_eq!(
        limiters.check(&fast, "second"),
        Ok(()),
        "the stale key was reclaimed"
    );
    tokio::time::sleep(Duration::from_millis(20)).await;
    assert_eq!(
        limiters.check(&fast, "third"),
        Err(RateLimitError::Unavailable),
        "a second sweep within the interval is skipped"
    );
}

#[test]
fn invalid_quotas_are_rejected() {
    let second = Duration::from_secs(1);
    for (name, rate, burst) in [
        ("", 1, 1),
        ("has space", 1, 1),
        ("ok", 0, 1),
        ("ok", 1, 0),
        ("ok", 1_000_001, 1),
    ] {
        assert_eq!(
            RateQuota::try_per(name, rate, second, burst),
            Err(RateQuotaError),
            "{name} {rate} {burst}"
        );
    }
    let long = "x".repeat(129);
    assert_eq!(RateQuota::try_per(long, 1, second, 1), Err(RateQuotaError));
    let widest = RateQuota::try_per("x".repeat(128), 1_000_000, second, 1_000_000);
    assert!(widest.is_ok());
    for period in [Duration::from_millis(500), Duration::from_secs(86_401)] {
        assert_eq!(RateQuota::try_per("ok", 1, period, 1), Err(RateQuotaError));
    }
    assert!(RateQuota::try_per("ok", 1, Duration::from_secs(86_400), 1).is_ok());
    assert_eq!(
        RateQuota::per_hour("ok", 1_000_000, 1),
        RateQuota::try_per("ok", 1_000_000, Duration::from_secs(3_600), 1).unwrap()
    );
}

/// 常量配额在编译期校验；运行期调用 `const fn` 构造非法配额时 panic，不会得到一个不生效的计数器。
#[test]
fn const_constructors_panic_on_invalid_values() {
    let panicked = std::panic::catch_unwind(|| RateQuota::per_minute("has space", 1, 1));
    assert!(panicked.is_err());
}

#[test]
fn limited_maps_to_429_with_retry_after_and_unavailable_to_503() {
    let limited = RateLimitError::Limited {
        retry_after: Duration::from_millis(1_500),
    };
    assert_eq!(limited.class(), FailureClass::Settled);
    assert!(!limited.may_have_executed());
    let error = AppErr::from(limited);
    assert_eq!(error.status(), StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(error.code(), Some("rate_limited"));
    assert_eq!(error.retry_after(), Some(Duration::from_secs(2)));

    let unavailable = RateLimitError::Unavailable;
    assert_eq!(unavailable.class(), FailureClass::NotExecuted);
    let error = AppErr::from(unavailable);
    assert_eq!(error.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(error.code(), Some("rate_limit_unavailable"));
    assert_eq!(error.retry_after(), Some(Duration::from_secs(1)));
}

/// plugin 发布的限流器与 HTTP 层同一后端；没有 Redis 时在进程内计数。
#[tokio::test]
async fn the_plugin_publishes_a_limiter_for_handlers() {
    let mut running = PluginHarness::new()
        .plugin(SecurityPlugin::new())
        .boot()
        .await
        .unwrap();
    let limiter = running.require_state::<RateLimiter>().unwrap();
    assert_eq!(
        format!("{limiter:?}"),
        "RateLimiter { backend: \"process\" }"
    );
    let export = quota("export", 1);
    spend(&limiter, &export, "account-1", 1).await;
    assert!(limiter.check(&export, "account-1").await.is_err());
    running.shutdown().await.unwrap();
}

#[cfg(feature = "security-redis")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires KXED_TEST_REDIS_URL pointing to a dedicated Redis or Valkey"]
async fn processes_share_one_handler_counter_in_redis() {
    let mut first = redis_harness().await;
    let mut second = redis_harness().await;
    let first_limiter = first.require_state::<RateLimiter>().unwrap();
    let second_limiter = second.require_state::<RateLimiter>().unwrap();
    assert_eq!(
        format!("{first_limiter:?}"),
        "RateLimiter { backend: \"redis\" }"
    );
    let account = fresh_account();

    let export = quota("export", 2);
    spend(&first_limiter, &export, &account, 2).await;
    assert!(matches!(
        second_limiter.check(&export, &account).await,
        Err(RateLimitError::Limited { retry_after }) if retry_after > Duration::ZERO
    ));
    spend(&second_limiter, &quota("sms", 1), &account, 1).await;
    let hourly = RateQuota::per_hour("sms", 1, 1);
    spend(&first_limiter, &hourly, &account, 1).await;
    assert!(matches!(
        second_limiter.check(&hourly, &account).await,
        Err(RateLimitError::Limited { retry_after }) if retry_after > Duration::from_secs(600)
    ));
    first.shutdown().await.unwrap();
    second.shutdown().await.unwrap();
}

/// Redis 后端的退回是一段 Lua 脚本，与进程内后端同一份合同；名字含 `shared`，由 `security-shared` 轮次选中。
#[cfg(feature = "security-redis")]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires KXED_TEST_REDIS_URL pointing to a dedicated Redis or Valkey"]
async fn shared_redis_refunds_are_atomic_and_capped_at_the_burst() {
    let mut running = redis_harness().await;
    let limiter = running.require_state::<RateLimiter>().unwrap();
    refund_contract(&limiter, &fresh_account()).await;
    running.shutdown().await.unwrap();
}

#[cfg(feature = "security-redis")]
async fn redis_harness() -> kxed_core::testing::RunningPluginHarness {
    let url = std::env::var("KXED_TEST_REDIS_URL")
        .expect("set KXED_TEST_REDIS_URL to a dedicated Redis or Valkey");
    PluginHarness::new()
        .config_override("redis.url", url.as_str())
        .config_override("security.rate_limit.backend", "redis")
        .config_override("security.rate_limit.backend_timeout", "2s")
        .plugin(crate::redis::RedisPlugin::new())
        .plugin(SecurityPlugin::new())
        .boot()
        .await
        .unwrap()
}

/// 共享库上多次运行互不冲突。
#[cfg(feature = "security-redis")]
fn fresh_account() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    format!("account-{nanos}")
}

#[test]
fn concurrent_reserve_slot_never_exceeds_capacity() {
    use super::process::Limiters;
    use std::sync::{Arc, Barrier};

    let capacity = 32;
    let limiters = Arc::new(Limiters::with_capacity(capacity));
    let export = quota("cap", 1);
    let barrier = Arc::new(Barrier::new(8));
    let mut handles = Vec::new();
    for thread in 0..8 {
        let (limiters, barrier, export) =
            (Arc::clone(&limiters), Arc::clone(&barrier), export.clone());
        handles.push(std::thread::spawn(move || {
            barrier.wait();
            (0..16)
                .filter(|i| limiters.check(&export, &format!("k-{thread}-{i}")).is_ok())
                .count()
        }));
    }
    let admitted: usize = handles.into_iter().map(|h| h.join().unwrap()).sum();
    assert_eq!(admitted, capacity);
}
