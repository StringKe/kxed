use super::primitives::{cache_with, until};
use super::*;
use kxed_core::testing::UNTESTED_LEASE as HELD;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

#[tokio::test]
async fn the_work_runs_once_and_the_lock_is_free_afterwards() {
    let cache = cache_with(&[]);
    let outcome = cache
        .run_exclusive("job", HELD, || async {
            assert!(cache.try_lock("job", HELD).await.unwrap().is_none());
            Ok::<_, CacheError>(7)
        })
        .await;
    assert_eq!(outcome, Ok(Some(7)));
    assert!(cache.try_lock("job", HELD).await.unwrap().is_some());
}

/// 已被持有时不调用 `work`，返回 `None`。
#[tokio::test]
async fn a_held_lock_skips_the_work() {
    let cache = cache_with(&[]);
    let held = cache.try_lock("job", HELD).await.unwrap().expect("free");
    let ran = AtomicBool::new(false);
    let outcome = cache
        .run_exclusive("job", HELD, || async {
            ran.store(true, Ordering::Relaxed);
            Ok::<_, CacheError>(())
        })
        .await;
    assert_eq!(outcome, Ok(None));
    assert!(!ran.load(Ordering::Relaxed));
    assert!(held.release().await.unwrap());
}

#[tokio::test]
async fn a_failed_work_releases_the_lock_and_keeps_its_error() {
    let cache = cache_with(&[]);
    let outcome = cache
        .run_exclusive("job", HELD, || async {
            Err::<(), _>(CacheError::NotACounter)
        })
        .await;
    assert_eq!(outcome, Err(CacheError::NotACounter));
    assert!(cache.try_lock("job", HELD).await.unwrap().is_some());
}

#[tokio::test]
async fn a_panicking_work_releases_the_lock() {
    let cache = cache_with(&[]);
    let worker = cache.clone();
    let joined = tokio::spawn(async move {
        worker
            .run_exclusive("job", HELD, || async {
                if worker.get("job").await.is_ok() {
                    panic!("work failed");
                }
                Ok::<_, CacheError>(())
            })
            .await
    })
    .await;
    assert!(joined.unwrap_err().is_panic());
    assert!(cache.try_lock("job", HELD).await.unwrap().is_some());
}

#[tokio::test]
async fn a_cancelled_work_releases_the_lock() {
    let cache = cache_with(&[]);
    let worker = cache.clone();
    let (started, running) = tokio::sync::oneshot::channel();
    let task = tokio::spawn(async move {
        worker
            .run_exclusive("job", HELD, || async move {
                started.send(()).unwrap();
                std::future::pending::<Result<(), CacheError>>().await
            })
            .await
    });
    running.await.unwrap();
    assert!(cache.try_lock("job", HELD).await.unwrap().is_none());
    task.abort();
    assert!(task.await.unwrap_err().is_cancelled());
    assert!(cache.try_lock("job", HELD).await.unwrap().is_some());
}

/// 锁在 `work` 结束前到期并被别人取得：释放得到 `false` 只记 warn，`work` 的结果照常返回，别人的锁不受影响。
#[tokio::test(flavor = "multi_thread")]
async fn a_lock_that_ended_early_keeps_the_result_and_the_next_holder() {
    let cache = cache_with(&[]);
    let outcome = cache
        .run_exclusive("job", Duration::from_millis(50), || async {
            let mut next = None;
            until("the expired lock to be taken", async || {
                next = cache.try_lock("job", HELD).await.unwrap();
                next.is_some()
            })
            .await;
            Ok::<_, CacheError>(next)
        })
        .await
        .unwrap();
    let next = outcome.expect("the work ran").expect("taken after expiry");
    assert!(cache.try_lock("job", HELD).await.unwrap().is_none());
    assert!(next.release().await.unwrap());
}
