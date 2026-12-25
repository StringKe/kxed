use super::{RateBudget, RateLimitError, RateLimiter, RateQuota};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::time::Duration;

#[tokio::test]
async fn ip_rate_limit_aggregates_ipv6_slash64_and_ipv4_mapped() {
    let limiter = RateLimiter::process_local();
    let quota = RateQuota::per_minute("otp_ip", 2, 2);

    let v6_a = IpAddr::V6("2001:db8:abcd:12::1".parse::<Ipv6Addr>().unwrap());
    let v6_b = IpAddr::V6("2001:db8:abcd:12::beef".parse::<Ipv6Addr>().unwrap());
    let v6_other = IpAddr::V6("2001:db8:abcd:13::1".parse::<Ipv6Addr>().unwrap());

    assert_eq!(RateLimiter::ip_key(v6_a), RateLimiter::ip_key(v6_b));
    assert_ne!(RateLimiter::ip_key(v6_a), RateLimiter::ip_key(v6_other));

    assert!(limiter.check_ip(&quota, v6_a).await.is_ok());
    assert!(limiter.check_ip(&quota, v6_b).await.is_ok());
    assert!(matches!(
        limiter.check_ip(&quota, v6_a).await,
        Err(RateLimitError::Limited { .. })
    ));
    // 另一 /64 前缀不受影响
    assert!(limiter.check_ip(&quota, v6_other).await.is_ok());

    // IPv4-mapped IPv6 与 IPv4 共享桶
    let v4 = IpAddr::V4(Ipv4Addr::new(203, 0, 113, 5));
    let v4_mapped = IpAddr::V6("::ffff:203.0.113.5".parse::<Ipv6Addr>().unwrap());
    assert_eq!(RateLimiter::ip_key(v4), RateLimiter::ip_key(v4_mapped));
    assert!(limiter.check_ip(&quota, v4).await.is_ok());
    assert!(limiter.check_ip(&quota, v4_mapped).await.is_ok());
    assert!(matches!(
        limiter.check_ip(&quota, v4).await,
        Err(RateLimitError::Limited { .. })
    ));

    limiter.clear_ip(&quota, v6_b).await.unwrap();
    assert!(limiter.check_ip(&quota, v6_a).await.is_ok());
}

#[tokio::test]
async fn dynamic_budget_supports_over_64_distinct_rpm_values_and_runtime_shrink() {
    let limiter = RateLimiter::process_local();

    // 同一个 scope 下使用 100 种不同 RPM，不能触发静态 MAX_QUOTAS=64 限制
    for rpm in 61_u32..=160 {
        let budget = RateBudget::try_per_minute(rpm, 2).unwrap();
        let caller = format!("caller-{rpm}");
        assert!(
            limiter
                .check_dynamic("ig_rpm", &caller, budget)
                .await
                .is_ok()
        );
        assert!(
            limiter
                .check_dynamic("ig_rpm", &caller, budget)
                .await
                .is_ok()
        );
        assert!(matches!(
            limiter.check_dynamic("ig_rpm", &caller, budget).await,
            Err(RateLimitError::Limited { .. })
        ));
    }

    // 动态调小预算：大预算消耗后调小，平滑收敛并按新预算拦截
    let high = RateBudget::try_per(60, Duration::from_secs(60), 10).unwrap();
    let low = RateBudget::try_per(60, Duration::from_secs(60), 2).unwrap();
    limiter
        .hit_dynamic("ig_rpm", "dyn-caller", high, 5)
        .await
        .unwrap();
    let status = limiter
        .peek_dynamic("ig_rpm", "dyn-caller", low)
        .await
        .unwrap();
    assert_eq!(status.remaining(), 0);
    assert!(matches!(
        limiter.check_dynamic("ig_rpm", "dyn-caller", low).await,
        Err(RateLimitError::Limited { .. })
    ));

    let after_refund = limiter
        .refund_dynamic("ig_rpm", "dyn-caller", low, 2)
        .await
        .unwrap();
    assert_eq!(after_refund.remaining(), 2);

    limiter.clear_dynamic("ig_rpm", "dyn-caller").await.unwrap();
    assert_eq!(
        limiter
            .peek_dynamic("ig_rpm", "dyn-caller", low)
            .await
            .unwrap()
            .remaining(),
        2
    );

    // 非法 scope fail-closed
    assert!(matches!(
        limiter.check_dynamic("bad scope", "k", low).await,
        Err(RateLimitError::Unavailable)
    ));
}

#[cfg(feature = "security-redis")]
#[tokio::test]
#[ignore = "requires local Redis instance at 127.0.0.1:6379"]
async fn redis_live_dynamic_budget_and_ipv6_prefix() {
    use crate::redis::RedisPlugin;
    use crate::security::SecurityPlugin;
    use kxed_core::testing::PluginHarness;
    use std::time::{SystemTime, UNIX_EPOCH};

    let url = std::env::var("REDIS_URL").unwrap_or_else(|_| "redis://127.0.0.1:6379".to_owned());
    let slug = format!(
        "rate_dyn_{}",
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    );
    let mut running = PluginHarness::new()
        .config_override("app.slug", slug)
        .config_override("redis.url", url)
        .config_override("security.rate_limit.backend", "redis")
        .plugin(RedisPlugin::new())
        .plugin(SecurityPlugin::new())
        .boot()
        .await
        .unwrap();

    let limiter = running.state::<RateLimiter>().unwrap();
    let v6_a = IpAddr::V6("2001:db8:99:1::1".parse::<Ipv6Addr>().unwrap());
    let v6_b = IpAddr::V6("2001:db8:99:1::2".parse::<Ipv6Addr>().unwrap());
    let budget = RateBudget::try_per_minute(120, 2).unwrap();

    assert!(
        limiter
            .check_dynamic_ip("api_ip", v6_a, budget)
            .await
            .is_ok()
    );
    assert!(
        limiter
            .check_dynamic_ip("api_ip", v6_b, budget)
            .await
            .is_ok()
    );
    assert!(matches!(
        limiter.check_dynamic_ip("api_ip", v6_a, budget).await,
        Err(RateLimitError::Limited { .. })
    ));

    // 同一调用方动态调大预算后延续已有在途消耗
    let caller = "tenant-redis";
    let b1 = RateBudget::try_per_minute(60, 2).unwrap();
    let b2 = RateBudget::try_per_minute(60, 4).unwrap();
    limiter
        .hit_dynamic("caller_rpm", caller, b1, 2)
        .await
        .unwrap();
    assert!(matches!(
        limiter.check_dynamic("caller_rpm", caller, b1).await,
        Err(RateLimitError::Limited { .. })
    ));
    let st = limiter
        .peek_dynamic("caller_rpm", caller, b2)
        .await
        .unwrap();
    assert_eq!(st.remaining(), 2);

    limiter.clear_dynamic("caller_rpm", caller).await.unwrap();
    limiter
        .clear_dynamic("api_ip", &RateLimiter::ip_key(v6_a))
        .await
        .unwrap();
    running.shutdown().await.unwrap();
}
