//! `run_exclusive` 在 Redis 后端上的释放路径：`work` panic 或被取消时由 drop 补发释放，释放失败时锁留在 Redis 里到 `ttl` 结束。
//! 锁的期限取 `UNTESTED_LEASE`，补发的释放没有生效时另一个进程在 `STORAGE_SETTLE` 内取不到锁，用例失败。

use super::{boot, harness, lock_key, prefix, remaining_ms, until_async};
use kxed_core::testing::UNTESTED_LEASE;
use kxed_plugins::cache::{Cache, CacheError};
use kxed_plugins::redis::RedisPool;
use kxed_plugins::redis::fred::interfaces::{ClientLike, KeysInterface};

async fn taken_by(other: &Cache, what: &str) {
    let mut next = None;
    until_async(what, async || {
        next = other.try_lock("job", UNTESTED_LEASE).await.unwrap();
        next.is_some()
    })
    .await;
    assert!(next.unwrap().release().await.unwrap());
}

/// `work` 运行期间另一个进程取不到锁；`work` panic 后另一个进程取得同一个 key。
#[tokio::test(flavor = "multi_thread")]
#[ignore = "requires KXED_TEST_CACHE_REDIS_URL pointing to a dedicated Redis or Valkey"]
async fn a_panicking_work_releases_the_lock_for_another_process() {
    let prefix = prefix("exclusive-panic");
    let (mut first, a) = boot(harness(&prefix)).await;
    let (mut second, b) = boot(harness(&prefix)).await;
    let other = b.clone();
    let joined = tokio::spawn(async move {
        a.run_exclusive("job", UNTESTED_LEASE, || async {
            if other
                .try_lock("job", UNTESTED_LEASE)
                .await
                .unwrap()
                .is_none()
            {
                panic!("work failed while holding the lock");
            }
            Ok::<_, CacheError>(())
        })
        .await
    })
    .await;
    assert!(
        joined.unwrap_err().is_panic(),
        "the other process was excluded"
    );
    taken_by(&b, "the panicked work's lock to be released").await;
    first.shutdown().await.unwrap();
    second.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "requires KXED_TEST_CACHE_REDIS_URL pointing to a dedicated Redis or Valkey"]
async fn a_cancelled_work_releases_the_lock_for_another_process() {
    let prefix = prefix("exclusive-cancel");
    let (mut first, a) = boot(harness(&prefix)).await;
    let (mut second, b) = boot(harness(&prefix)).await;
    let (started, ready) = tokio::sync::oneshot::channel();
    let task = tokio::spawn(async move {
        a.run_exclusive("job", UNTESTED_LEASE, || async move {
            started.send(()).unwrap();
            std::future::pending::<Result<(), CacheError>>().await
        })
        .await
    });
    ready.await.unwrap();
    assert!(b.try_lock("job", UNTESTED_LEASE).await.unwrap().is_none());
    task.abort();
    assert!(task.await.unwrap_err().is_cancelled());
    taken_by(&b, "the cancelled work's lock to be released").await;
    first.shutdown().await.unwrap();
    second.shutdown().await.unwrap();
}

/// `work` 做完后连接断开、释放失败：结果照常返回，锁 key 仍带期限留在 Redis 里，另一个进程此刻取不到。
#[tokio::test]
#[ignore = "requires KXED_TEST_CACHE_REDIS_URL pointing to a dedicated Redis or Valkey"]
async fn a_failed_release_keeps_the_result_and_the_lock_until_its_ttl() {
    let prefix = prefix("exclusive");
    let (mut first, cache) =
        boot(harness(&prefix).config_override("redis.command_timeout", "500ms")).await;
    let (mut second, other) = boot(harness(&prefix)).await;
    let pool = first.state::<RedisPool>().unwrap();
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
    assert!(
        other
            .try_lock("job", UNTESTED_LEASE)
            .await
            .unwrap()
            .is_none()
    );
    let observer = second.state::<RedisPool>().unwrap();
    let key = lock_key(&prefix, "job");
    let remaining = remaining_ms(&observer, &key).await;
    assert!(remaining > 0, "the lock stays until its ttl: {remaining}");
    let _: i64 = observer.del(key.as_str()).await.unwrap();
    let _ = first.shutdown().await;
    second.shutdown().await.unwrap();
}
