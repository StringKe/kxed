//! 逐 key 期限、条件写、锁、计数与 get_or_compute 在共享 Redis 上的全集群语义：两个句柄代表两个进程。

use super::{boot, harness, lock_key, prefix, remaining_millis, until_async, value_key};
use kxed_core::testing::UNTESTED_LEASE;
use kxed_plugin_cache::CacheError;
use kxed_plugin_redis::fred::interfaces::{ClientLike, KeysInterface};
use kxed_plugin_redis::{fred, RedisPool};
use std::time::Duration;

/// 命令已到服务端但响应超时：计数与条件写报 `Indeterminate`，不报可原样重发的 `Unavailable`。
/// `CLIENT PAUSE ALL` 挂住全部命令；generation 先读进本进程，失败只落在写命令上。
#[tokio::test]
#[ignore = "requires KXED_TEST_CACHE_REDIS_URL pointing to a dedicated Redis or Valkey"]
async fn writes_that_time_out_after_sending_are_indeterminate() {
    let prefix = prefix("indeterminate");
    let (mut running, cache) = boot(
        harness(&prefix)
            .config_override("redis.command_timeout", "300ms")
            .config_override("cache.redis.generation_refresh_interval", "60s"),
    )
    .await;
    let pool = running.state::<RedisPool>().unwrap();
    let window = Duration::from_secs(60);
    assert!(cache.get("warm").await.unwrap().is_none());
    let _: String = pool
        .custom(fred::cmd!("CLIENT"), vec!["PAUSE", "2000", "ALL"])
        .await
        .unwrap();
    let (counted, leased) = tokio::join!(
        cache.increment("hits", 1, window),
        cache.insert_if_absent("lease", &b"a"[..], window),
    );
    assert_eq!(counted, Err(CacheError::Indeterminate));
    assert_eq!(leased, Err(CacheError::Indeterminate));
    until_async("the pause to end", async || {
        cache.increment("after", 1, window).await.is_ok()
    })
    .await;
    running.shutdown().await.unwrap();
}

#[tokio::test]
#[ignore = "requires KXED_TEST_CACHE_REDIS_URL pointing to a dedicated Redis or Valkey"]
async fn a_per_key_ttl_sets_the_server_expiry() {
    let prefix = prefix("per-key-ttl");
    let (mut running, cache) =
        boot(harness(&prefix).config_override("cache.time_to_live", "1s")).await;
    let pool = running.state::<RedisPool>().unwrap();
    cache
        .insert_with_ttl("long", &b"v"[..], Duration::from_secs(3_600))
        .await
        .unwrap();
    let long = remaining_millis(&pool, &value_key(&prefix, "long")).await;
    assert!(
        long > 60_000,
        "the per-key ttl replaces time_to_live: {long}"
    );
    cache
        .insert_with_ttl("short", &b"v"[..], Duration::from_millis(50))
        .await
        .unwrap();
    until_async("the per-key ttl to expire", async || {
        cache.get("short").await.unwrap().is_none()
    })
    .await;
    assert!(cache.get("long").await.unwrap().is_some());
    running.shutdown().await.unwrap();
}

#[tokio::test]
#[ignore = "requires KXED_TEST_CACHE_REDIS_URL pointing to a dedicated Redis or Valkey"]
async fn insert_if_absent_admits_one_process_until_the_lease_expires() {
    let prefix = prefix("lease");
    let (mut first, a) = boot(harness(&prefix)).await;
    let (mut second, b) = boot(harness(&prefix)).await;
    let pool = first.state::<RedisPool>().unwrap();
    let lease = Duration::from_secs(60);
    assert!(a.insert_if_absent("lock", &b"a"[..], lease).await.unwrap());
    assert!(!b.insert_if_absent("lock", &b"b"[..], lease).await.unwrap());
    assert_eq!(b.get("lock").await.unwrap().as_deref(), Some(&b"a"[..]));
    let ttl = remaining_millis(&pool, &value_key(&prefix, "lock")).await;
    assert!(
        ttl > 0 && ttl <= 60_000,
        "the lease carries its own PX: {ttl}"
    );
    let _: i64 = pool
        .pexpire(value_key(&prefix, "lock").as_str(), 1, None)
        .await
        .unwrap();
    until_async(
        "the expired lease to be taken by the other process",
        async || b.insert_if_absent("lock", &b"b"[..], lease).await.unwrap(),
    )
    .await;
    assert_eq!(a.get("lock").await.unwrap().as_deref(), Some(&b"b"[..]));
    assert_eq!(
        a.insert_if_absent("big", vec![0_u8; 65], lease).await,
        Err(CacheError::ValueTooLarge)
    );
    first.shutdown().await.unwrap();
    second.shutdown().await.unwrap();
}

/// 持有期间另一个进程取不到，`release` 后立即可取；到期后被接手的锁不被前一个持有者的 `release` 删掉。
#[tokio::test]
#[ignore = "requires KXED_TEST_CACHE_REDIS_URL pointing to a dedicated Redis or Valkey"]
async fn a_lock_admits_one_process_and_only_its_holder_releases_it() {
    let prefix = prefix("try-lock");
    let (mut first, a) = boot(harness(&prefix)).await;
    let (mut second, b) = boot(harness(&prefix)).await;
    let pool = first.state::<RedisPool>().unwrap();
    let held = a.try_lock("job", UNTESTED_LEASE).await.unwrap();
    assert!(held.is_some());
    assert!(b.try_lock("job", UNTESTED_LEASE).await.unwrap().is_none());
    assert!(held.unwrap().release().await.unwrap());
    let stale = b.try_lock("job", UNTESTED_LEASE).await.unwrap();
    assert!(stale.is_some(), "a released lock is free at once");
    let _: i64 = pool
        .pexpire(lock_key(&prefix, "job").as_str(), 1, None)
        .await
        .unwrap();
    let mut next = None;
    until_async(
        "the expired lock to be taken by the other process",
        async || {
            next = a.try_lock("job", UNTESTED_LEASE).await.unwrap();
            next.is_some()
        },
    )
    .await;
    assert!(!stale.unwrap().release().await.unwrap());
    assert!(b.try_lock("job", UNTESTED_LEASE).await.unwrap().is_none());
    assert!(next.unwrap().release().await.unwrap());

    let attempts = (0..16).map(|index| {
        let cache = if index % 2 == 0 { a.clone() } else { b.clone() };
        tokio::spawn(async move { cache.try_lock("race", UNTESTED_LEASE).await.unwrap() })
    });
    let mut holders = Vec::new();
    for attempt in attempts.collect::<Vec<_>>() {
        holders.extend(attempt.await.unwrap());
    }
    assert_eq!(holders.len(), 1);
    assert!(holders.pop().unwrap().release().await.unwrap());
    first.shutdown().await.unwrap();
    second.shutdown().await.unwrap();
}

/// 锁 key 不带 generation、`PX` 只取锁的 `ttl`：`time_to_idle` 截不短它，`invalidate` 与 `invalidate_all` 也不释放它。
#[tokio::test]
#[ignore = "requires KXED_TEST_CACHE_REDIS_URL pointing to a dedicated Redis or Valkey"]
async fn a_lock_ignores_time_to_idle_and_invalidation() {
    let prefix = prefix("lock-scope");
    let idle = |harness: kxed_core::testing::PluginHarness| {
        harness.config_override("cache.time_to_idle", "1s")
    };
    let (mut first, a) = boot(idle(harness(&prefix))).await;
    let (mut second, b) = boot(idle(harness(&prefix))).await;
    let pool = first.state::<RedisPool>().unwrap();
    let held = a
        .try_lock("job", UNTESTED_LEASE)
        .await
        .unwrap()
        .expect("free");
    let remaining = remaining_millis(&pool, &lock_key(&prefix, "job")).await;
    assert!(
        remaining > 60_000,
        "the lock keeps its own ttl: {remaining}"
    );
    a.invalidate("job").await.unwrap();
    a.invalidate_all().await.unwrap();
    assert!(
        a.try_lock("job", UNTESTED_LEASE).await.unwrap().is_none(),
        "the invalidating process already uses the new generation"
    );
    assert!(b.try_lock("job", UNTESTED_LEASE).await.unwrap().is_none());
    assert!(held.release().await.unwrap());
    first.shutdown().await.unwrap();
    second.shutdown().await.unwrap();
}

/// `work` 做完后连接断开、释放失败：结果照常返回，锁留到 `ttl` 结束。
#[tokio::test]
#[ignore = "requires KXED_TEST_CACHE_REDIS_URL pointing to a dedicated Redis or Valkey"]
async fn a_failed_release_keeps_the_result_of_run_exclusive() {
    let prefix = prefix("exclusive");
    let (mut running, cache) =
        boot(harness(&prefix).config_override("redis.command_timeout", "500ms")).await;
    let pool = running.state::<RedisPool>().unwrap();
    let outcome = cache
        .run_exclusive("job", UNTESTED_LEASE, || async {
            pool.quit().await.unwrap();
            Ok::<_, CacheError>(7)
        })
        .await;
    assert_eq!(outcome, Ok(Some(7)));
    assert_eq!(
        cache.try_lock("job", UNTESTED_LEASE).await.err(),
        Some(CacheError::Unavailable),
        "the connection is gone, so the release above failed too"
    );
    let _ = running.shutdown().await;
}

#[tokio::test]
#[ignore = "requires KXED_TEST_CACHE_REDIS_URL pointing to a dedicated Redis or Valkey"]
async fn increments_from_two_processes_add_up_and_keep_the_first_expiry() {
    let prefix = prefix("counter");
    let (mut first, a) = boot(harness(&prefix)).await;
    let (mut second, b) = boot(harness(&prefix)).await;
    let pool = first.state::<RedisPool>().unwrap();
    let window = Duration::from_secs(60);
    let adders = (0..32).map(|index| {
        let cache = if index % 2 == 0 { a.clone() } else { b.clone() };
        tokio::spawn(async move { cache.increment("hits", 1, window).await.unwrap() })
    });
    for adder in adders.collect::<Vec<_>>() {
        adder.await.unwrap();
    }
    assert_eq!(a.increment("hits", 0, window).await, Ok(32));
    let key = value_key(&prefix, "hits");
    let _: i64 = pool.pexpire(key.as_str(), 5_000, None).await.unwrap();
    assert_eq!(b.increment("hits", 1, window).await, Ok(33));
    let kept = remaining_millis(&pool, &key).await;
    assert!(
        kept > 0 && kept <= 5_000,
        "later increments keep the expiry: {kept}"
    );
    assert!(
        a.get("hits").await.unwrap().is_none(),
        "a counter is not a cache value"
    );

    a.insert("value", &b"7"[..]).await.unwrap();
    assert_eq!(
        b.increment("value", 1, window).await,
        Err(CacheError::NotACounter)
    );
    assert_eq!(b.increment("max", i64::MAX, window).await, Ok(i64::MAX));
    assert_eq!(
        a.increment("max", 1, window).await,
        Err(CacheError::NotACounter)
    );
    first.shutdown().await.unwrap();
    second.shutdown().await.unwrap();
}

#[tokio::test]
#[ignore = "requires KXED_TEST_CACHE_REDIS_URL pointing to a dedicated Redis or Valkey"]
async fn get_or_compute_returns_the_value_another_process_wrote_first() {
    let prefix = prefix("compute");
    let (mut first, a) = boot(harness(&prefix)).await;
    let (mut second, b) = boot(harness(&prefix)).await;
    let ttl = Duration::from_secs(60);
    let written = a
        .get_or_compute("k", ttl, || async {
            Ok::<_, CacheError>(b"first".to_vec())
        })
        .await
        .unwrap();
    let read = b
        .get_or_compute("k", ttl, || async {
            Ok::<_, CacheError>(b"second".to_vec())
        })
        .await
        .unwrap();
    assert_eq!((&*written, &*read), (&b"first"[..], &b"first"[..]));
    first.shutdown().await.unwrap();
    second.shutdown().await.unwrap();
}
