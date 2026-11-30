use super::support::{boot_with_cache, otp_service};
use crate::otp::{OtpError, OtpIssueOptions};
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
