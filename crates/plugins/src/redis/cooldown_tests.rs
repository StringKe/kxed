use super::{CooldownDeduper, RedisConfig, RedisError};
use kxed_core::crypto::AppConfig;
use kxed_core::ConfigLoader;
use std::sync::Arc;
use std::time::Duration;

fn app_config_with_slug(slug: Option<&str>) -> Arc<AppConfig> {
    let mut loader = ConfigLoader::testing();
    if let Some(slug) = slug {
        loader = loader.with_override("app.slug", slug).unwrap();
    }
    loader.load().unwrap().config::<AppConfig>().unwrap()
}

#[tokio::test(start_paused = true)]
async fn cooldown_deduper_supports_six_hour_window_expiry_and_remaining() {
    let deduper = CooldownDeduper::in_memory().with_namespace("alerts");
    assert_eq!(deduper.key_prefix(), "alerts:cooldown");

    let six_hours = Duration::from_secs(6 * 3600);
    assert!(deduper.try_acquire("disk-full", six_hours).await.unwrap());
    assert!(!deduper.try_acquire("disk-full", six_hours).await.unwrap());

    let remaining = deduper.remaining("disk-full").await.unwrap().unwrap();
    assert!(remaining <= six_hours && remaining > Duration::from_secs(5 * 3600));

    tokio::time::advance(Duration::from_secs(6 * 3600 - 1)).await;
    assert!(!deduper.try_acquire("disk-full", six_hours).await.unwrap());
    assert!(deduper.remaining("disk-full").await.unwrap().is_some());

    tokio::time::advance(Duration::from_secs(2)).await;
    assert_eq!(deduper.remaining("disk-full").await.unwrap(), None);
    assert!(deduper.try_acquire("disk-full", six_hours).await.unwrap());
}

#[tokio::test]
async fn cooldown_deduper_clear_allows_immediate_reacquire() {
    let deduper = CooldownDeduper::in_memory();
    assert!(deduper
        .try_acquire("alert:1", Duration::from_secs(60))
        .await
        .unwrap());
    assert!(!deduper
        .try_acquire("alert:1", Duration::from_secs(60))
        .await
        .unwrap());

    deduper.clear("alert:1").await.unwrap();
    assert_eq!(deduper.remaining("alert:1").await.unwrap(), None);
    assert!(deduper
        .try_acquire("alert:1", Duration::from_secs(60))
        .await
        .unwrap());
}

#[tokio::test]
async fn cooldown_deduper_rejects_empty_key_and_zero_duration() {
    let deduper = CooldownDeduper::in_memory();
    assert_eq!(
        deduper.try_acquire("", Duration::from_secs(10)).await,
        Err(RedisError::Rejected)
    );
    assert_eq!(
        deduper.try_acquire("k", Duration::ZERO).await,
        Err(RedisError::Rejected)
    );
    assert_eq!(deduper.remaining("").await, Err(RedisError::Rejected));
    assert_eq!(deduper.clear("").await, Err(RedisError::Rejected));
}

#[tokio::test]
async fn cooldown_deduper_reuses_app_namespace_prefix() {
    let repo = ConfigLoader::testing()
        .with_override("redis.url", "redis://127.0.0.1:6379")
        .unwrap()
        .load()
        .unwrap();
    let redis_cfg = repo.config::<RedisConfig>().unwrap();
    let pool = redis_cfg
        .build_pool(redis_cfg.client_config().await.unwrap())
        .unwrap();

    assert_eq!(
        CooldownDeduper::for_app(pool.clone(), &app_config_with_slug(None)).key_prefix(),
        "kxed:cooldown"
    );
    assert_eq!(
        CooldownDeduper::for_app(pool.clone(), &app_config_with_slug(Some("billing"))).key_prefix(),
        "billing:cooldown"
    );
    assert_eq!(
        CooldownDeduper::new(pool)
            .with_key_prefix("custom:cd:")
            .key_prefix(),
        "custom:cd"
    );
}

#[tokio::test]
#[ignore = "requires a running Redis server at KXED_TEST_REDIS_URL or redis://127.0.0.1:6379"]
async fn real_redis_cooldown_deduper_end_to_end() {
    use fred::prelude::ClientLike;

    let url = std::env::var("KXED_TEST_REDIS_URL")
        .unwrap_or_else(|_| "redis://127.0.0.1:6379".to_owned());
    let repo = ConfigLoader::testing()
        .with_override("redis.url", url)
        .unwrap()
        .load()
        .unwrap();
    let cfg = repo.config::<RedisConfig>().unwrap();
    let pool = cfg.build_pool(cfg.client_config().await.unwrap()).unwrap();
    let _conn = pool.connect();
    pool.wait_for_connect().await.unwrap();

    let suffix = format!("cd-test-{}", std::process::id());
    let deduper = CooldownDeduper::new(pool.clone()).with_namespace(&suffix);
    deduper.clear("alert").await.unwrap();
    assert!(deduper
        .try_acquire("alert", Duration::from_secs(30))
        .await
        .unwrap());
    assert!(!deduper
        .try_acquire("alert", Duration::from_secs(30))
        .await
        .unwrap());
    assert!(deduper.remaining("alert").await.unwrap().is_some());
    deduper.clear("alert").await.unwrap();
    assert_eq!(deduper.remaining("alert").await.unwrap(), None);

    let _ = pool.quit().await;
}

#[tokio::test]
async fn proptest_cooldown_arbitrary_durations_never_panic() {
    use crate::proptest_support::Rng;

    let deduper = CooldownDeduper::in_memory();
    for (idx, duration) in [
        Duration::ZERO,
        Duration::from_nanos(1),
        Duration::from_millis(1),
        Duration::from_secs(60),
        Duration::from_millis(i64::MAX as u64),
        Duration::from_secs(u64::MAX),
        Duration::MAX,
    ]
    .into_iter()
    .enumerate()
    {
        let key = format!("edge:{idx}");
        let result = deduper.try_acquire(&key, duration).await;
        match duration {
            d if d.is_zero() || d == Duration::MAX || d.as_secs() == u64::MAX => {
                assert_eq!(result, Err(RedisError::Rejected), "duration={duration:?}");
            }
            d if d == Duration::from_millis(i64::MAX as u64) => {
                assert!(
                    matches!(result, Ok(true) | Err(RedisError::Rejected)),
                    "duration={duration:?} result={result:?}"
                );
                if result == Ok(true) {
                    assert!(deduper.clear(&key).await.is_ok());
                }
            }
            _ => {
                assert_eq!(result, Ok(true), "duration={duration:?}");
                assert!(deduper.clear(&key).await.is_ok());
            }
        }
    }

    for case in 0..128_u64 {
        let seed = 0xc001_d00d_u64.wrapping_add(case.wrapping_mul(0x9e37_79b9_7f4a_7c15));
        let mut rng = Rng::new(seed);
        let duration = match rng.usize(5) {
            0 => Duration::ZERO,
            1 => Duration::from_nanos(rng.next_u64() % 1_000_000 + 1),
            2 => Duration::from_millis(rng.next_u64() % 86_400_000 + 1),
            3 => Duration::new(rng.next_u64(), (rng.next_u64() % 1_000_000_000) as u32),
            _ => Duration::MAX,
        };
        let key = format!("prop:{case}");
        match deduper.try_acquire(&key, duration).await {
            Ok(true) => {
                assert_eq!(
                    deduper.try_acquire(&key, Duration::from_secs(10)).await,
                    Ok(false),
                    "seed={seed}"
                );
                assert!(
                    deduper.remaining(&key).await.unwrap().is_some(),
                    "seed={seed}"
                );
                deduper.clear(&key).await.unwrap();
                assert_eq!(deduper.remaining(&key).await.unwrap(), None, "seed={seed}");
            }
            Err(RedisError::Rejected) => {
                assert_eq!(deduper.remaining(&key).await.unwrap(), None, "seed={seed}");
            }
            other => panic!("unexpected result {other:?} for seed={seed} duration={duration:?}"),
        }
    }
}
