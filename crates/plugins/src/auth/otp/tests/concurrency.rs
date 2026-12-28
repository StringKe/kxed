use super::support::{boot_with_cache, otp_service};
use crate::auth::otp::format::storage_key;
use crate::auth::otp::{
    CacheOtpStore, OtpConfig, OtpError, OtpIssueOptions, OtpService, OtpStore, OtpStoreDecision,
    OtpStoreMutation,
};
use crate::cache::Cache;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Barrier;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn sixteen_concurrent_verifications_allow_strictly_one_success() {
    let mut running = boot_with_cache().await;
    let otp = otp_service(&running);
    let issued = otp
        .issue(
            "transfer",
            "account:777",
            OtpIssueOptions::new()
                .with_ttl(Duration::from_secs(60))
                .with_cooldown(Duration::ZERO),
        )
        .await
        .unwrap();

    const WORKERS: usize = 16;
    let barrier = Arc::new(Barrier::new(WORKERS));
    let mut handles = Vec::with_capacity(WORKERS);
    for _ in 0..WORKERS {
        let service = otp.clone();
        let code = issued.code.clone();
        let gate = barrier.clone();
        handles.push(tokio::spawn(async move {
            gate.wait().await;
            service.verify("transfer", "account:777", &code).await
        }));
    }

    let mut successes = 0_usize;
    let mut not_found = 0_usize;
    for handle in handles {
        match handle.await.unwrap() {
            Ok(verified) => {
                assert_eq!(verified.purpose, "transfer");
                assert_eq!(verified.target, "account:777");
                successes += 1;
            }
            Err(OtpError::NotFound) => not_found += 1,
            Err(other) => panic!("unexpected concurrent verify error: {other:?}"),
        }
    }

    assert_eq!(successes, 1, "strictly one caller may consume the otp");
    assert_eq!(not_found, WORKERS - 1);
    assert_eq!(otp.metrics().verify_total(), 1);
    running.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_wrong_attempts_count_accurately_and_lock_exactly_once() {
    let mut running = boot_with_cache().await;
    let otp = otp_service(&running);
    let issued = otp
        .issue(
            "login",
            "account:888",
            OtpIssueOptions::new()
                .with_ttl(Duration::from_secs(60))
                .with_cooldown(Duration::ZERO)
                .with_max_attempts(5),
        )
        .await
        .unwrap();
    let wrong = if issued.code == "000000" {
        "999999"
    } else {
        "000000"
    };

    const WORKERS: usize = 10;
    let barrier = Arc::new(Barrier::new(WORKERS));
    let mut handles = Vec::with_capacity(WORKERS);
    for _ in 0..WORKERS {
        let service = otp.clone();
        let gate = barrier.clone();
        handles.push(tokio::spawn(async move {
            gate.wait().await;
            service.verify("login", "account:888", wrong).await
        }));
    }

    let mut invalid = 0_usize;
    let mut locked = 0_usize;
    let mut not_found = 0_usize;
    for handle in handles {
        match handle.await.unwrap() {
            Err(OtpError::InvalidCode { .. }) => invalid += 1,
            Err(OtpError::Locked) => locked += 1,
            Err(OtpError::NotFound) => not_found += 1,
            other => panic!("unexpected outcome under wrong attempts: {other:?}"),
        }
    }

    assert_eq!(invalid, 4);
    assert_eq!(locked, 1);
    assert_eq!(not_found, WORKERS - 5);
    assert_eq!(otp.metrics().verify_lock_total(), 1);
    running.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn lease_expiry_during_verify_rejects_stale_holder_without_double_consume() {
    let mut running = boot_with_cache().await;
    let cache = running.require_state::<Cache>().unwrap();
    let prefix = "test:otp:lease_verify";
    let store_a = Arc::new(
        CacheOtpStore::new(cache.clone(), prefix).with_lock_ttl(Duration::from_millis(30)),
    );
    let store_b = Arc::new(CacheOtpStore::new(cache, prefix));
    let service_b = OtpService::new(store_b.clone(), OtpConfig::default());

    let issued = service_b
        .issue(
            "withdraw",
            "user:lease-1",
            OtpIssueOptions::new()
                .with_ttl(Duration::from_secs(60))
                .with_cooldown(Duration::ZERO),
        )
        .await
        .unwrap();
    let key = storage_key("withdraw", "user:lease-1");

    let (read_tx, read_rx) = std::sync::mpsc::channel::<()>();
    let (resume_tx, resume_rx) = std::sync::mpsc::channel::<()>();

    let stale_task = {
        let store_a = store_a.clone();
        let key = key.clone();
        tokio::spawn(async move {
            store_a
                .transact(
                    &key,
                    Box::new(move |current| {
                        read_tx.send(()).unwrap();
                        resume_rx.recv().unwrap();
                        OtpStoreDecision {
                            mutation: OtpStoreMutation::Delete,
                            outcome: Ok(current),
                        }
                    }),
                )
                .await
        })
    };

    read_rx.recv().unwrap();
    // 等待实例 A 的分布式锁租约过期，模拟跨节点长暂停/GC 越过租约期限。
    tokio::time::sleep(Duration::from_millis(80)).await;

    // 实例 B 在租约过期后接管并成功消费该一次性验证码。
    let verified = service_b
        .verify("withdraw", "user:lease-1", &issued.code)
        .await
        .expect("node B must consume the otp after node A lease expires");
    assert_eq!(verified.target, "user:lease-1");

    // 实例 A 恢复并尝试删除原记录：remove_if_equal 检测到记录已不在，必须拒绝而非再次返回成功。
    resume_tx.send(()).unwrap();
    let stale_outcome = stale_task.await.unwrap();
    assert!(
        matches!(stale_outcome, Err(OtpError::Busy)),
        "stale holder after lease expiry must fail with Busy, got {stale_outcome:?}"
    );

    running.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn lease_expiry_stale_delete_does_not_remove_reissued_otp() {
    let mut running = boot_with_cache().await;
    let cache = running.require_state::<Cache>().unwrap();
    let prefix = "test:otp:lease_reissue";
    let store_a = Arc::new(
        CacheOtpStore::new(cache.clone(), prefix).with_lock_ttl(Duration::from_millis(30)),
    );
    let store_b = Arc::new(CacheOtpStore::new(cache, prefix));
    let service_b = OtpService::new(store_b, OtpConfig::default());

    let first = service_b
        .issue(
            "withdraw",
            "user:lease-2",
            OtpIssueOptions::new()
                .with_ttl(Duration::from_secs(60))
                .with_cooldown(Duration::ZERO),
        )
        .await
        .unwrap();
    let key = storage_key("withdraw", "user:lease-2");

    let (read_tx, read_rx) = std::sync::mpsc::channel::<()>();
    let (resume_tx, resume_rx) = std::sync::mpsc::channel::<()>();

    let stale_task = {
        let store_a = store_a.clone();
        let key = key.clone();
        tokio::spawn(async move {
            store_a
                .transact(
                    &key,
                    Box::new(move |current| {
                        read_tx.send(()).unwrap();
                        resume_rx.recv().unwrap();
                        OtpStoreDecision {
                            mutation: OtpStoreMutation::Delete,
                            outcome: Ok(current),
                        }
                    }),
                )
                .await
        })
    };

    read_rx.recv().unwrap();
    tokio::time::sleep(Duration::from_millis(80)).await;

    // 实例 B 消费旧码后又签发了新码。
    service_b
        .verify("withdraw", "user:lease-2", &first.code)
        .await
        .unwrap();
    let second = service_b
        .issue(
            "withdraw",
            "user:lease-2",
            OtpIssueOptions::new()
                .with_ttl(Duration::from_secs(60))
                .with_cooldown(Duration::ZERO),
        )
        .await
        .unwrap();

    resume_tx.send(()).unwrap();
    assert!(matches!(stale_task.await.unwrap(), Err(OtpError::Busy)));

    // 旧持有者不得误删新签发的 OTP，新码仍可正常校验一次。
    let verified = service_b
        .verify("withdraw", "user:lease-2", &second.code)
        .await
        .expect("reissued otp must remain intact after stale delete");
    assert_eq!(verified.target, "user:lease-2");

    running.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn lease_expiry_stale_save_does_not_resurrect_consumed_otp() {
    let mut running = boot_with_cache().await;
    let cache = running.require_state::<Cache>().unwrap();
    let prefix = "test:otp:lease_save";
    let store_a = Arc::new(
        CacheOtpStore::new(cache.clone(), prefix).with_lock_ttl(Duration::from_millis(30)),
    );
    let store_b = Arc::new(CacheOtpStore::new(cache, prefix));
    let service_b = OtpService::new(store_b.clone(), OtpConfig::default());

    let issued = service_b
        .issue(
            "login",
            "user:lease-3",
            OtpIssueOptions::new()
                .with_ttl(Duration::from_secs(60))
                .with_cooldown(Duration::ZERO),
        )
        .await
        .unwrap();
    let key = storage_key("login", "user:lease-3");

    let (read_tx, read_rx) = std::sync::mpsc::channel::<()>();
    let (resume_tx, resume_rx) = std::sync::mpsc::channel::<()>();

    let stale_task = {
        let store_a = store_a.clone();
        let key = key.clone();
        tokio::spawn(async move {
            store_a
                .transact(
                    &key,
                    Box::new(move |current| {
                        read_tx.send(()).unwrap();
                        resume_rx.recv().unwrap();
                        let mut updated = current.expect("record existed when read");
                        updated.attempts += 1;
                        OtpStoreDecision {
                            mutation: OtpStoreMutation::Save {
                                record: updated,
                                ttl: Duration::from_secs(60),
                            },
                            outcome: Err(OtpError::InvalidCode {
                                remaining_attempts: 4,
                            }),
                        }
                    }),
                )
                .await
        })
    };

    read_rx.recv().unwrap();
    tokio::time::sleep(Duration::from_millis(80)).await;

    // 实例 B 在实例 A 暂停期间消费了验证码。
    service_b
        .verify("login", "user:lease-3", &issued.code)
        .await
        .unwrap();

    // 实例 A 恢复后尝试写回 attempts+1：compare_and_swap 检测到原值已被消费，必须失败且不能让记录重新出现。
    resume_tx.send(()).unwrap();
    assert!(matches!(stale_task.await.unwrap(), Err(OtpError::Busy)));
    assert!(
        store_b.load(&key).await.unwrap().is_none(),
        "stale save must not resurrect consumed otp"
    );

    running.shutdown().await.unwrap();
}
