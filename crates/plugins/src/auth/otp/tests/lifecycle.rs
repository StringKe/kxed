use super::support::{boot_with_cache, otp_service};
use crate::auth::otp::{OtpError, OtpFormat, OtpIssueOptions};
use kxed_core::testing::STORAGE_SETTLE;
use serde_json::json;
use std::time::{Duration, Instant};

#[tokio::test]
async fn issue_verify_and_metadata_round_trip_consumes_code_once() {
    let mut running = boot_with_cache().await;
    let otp = otp_service(&running);
    let metadata = json!({ "order_id": "ord_42", "amount": 199 });

    let issued = otp
        .issue(
            "withdraw",
            "user:42",
            OtpIssueOptions::new()
                .with_ttl(Duration::from_secs(120))
                .with_cooldown(Duration::from_secs(30))
                .with_metadata(metadata.clone()),
        )
        .await
        .unwrap();
    assert_eq!(issued.code.len(), 6);
    assert!(!format!("{issued:?}").contains(&issued.code));

    let status = otp
        .inspect("withdraw", "user:42")
        .await
        .unwrap()
        .expect("status should exist before verification");
    assert_eq!(status.attempts, 0);
    assert_eq!(status.remaining_attempts, 5);
    assert!(status.remaining_ttl > Duration::ZERO);
    assert!(status.cooldown_remaining > Duration::ZERO);

    let verified = otp
        .verify("withdraw", "user:42", &issued.code)
        .await
        .unwrap();
    assert_eq!(verified.purpose, "withdraw");
    assert_eq!(verified.target, "user:42");
    assert_eq!(verified.metadata, Some(metadata));
    assert_eq!(verified.issued_at, issued.issued_at);

    assert!(matches!(
        otp.verify("withdraw", "user:42", &issued.code).await,
        Err(OtpError::NotFound)
    ));
    assert!(otp.inspect("withdraw", "user:42").await.unwrap().is_none());
    assert_eq!(otp.metrics().issue_total(), 1);
    assert_eq!(otp.metrics().verify_total(), 1);
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn purpose_domains_are_strictly_isolated_for_the_same_target() {
    let mut running = boot_with_cache().await;
    let otp = otp_service(&running);

    let login = otp
        .issue(
            "login",
            "+8613800138000",
            OtpIssueOptions::new().with_cooldown(Duration::from_secs(60)),
        )
        .await
        .unwrap();
    let withdraw = otp
        .issue(
            "withdraw",
            "+8613800138000",
            OtpIssueOptions::new().with_cooldown(Duration::from_secs(60)),
        )
        .await
        .unwrap();

    // `login` 的码绝不能用于 `withdraw` 域。
    assert!(matches!(
        otp.verify("withdraw", "+8613800138000", &login.code).await,
        Err(OtpError::InvalidCode { .. })
    ));
    assert!(
        otp.verify("login", "+8613800138000", &login.code)
            .await
            .is_ok()
    );
    assert!(
        otp.verify("withdraw", "+8613800138000", &withdraw.code)
            .await
            .is_ok()
    );
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn cooldown_rejects_early_reissue_and_reissue_invalidates_previous_code() {
    let mut running = boot_with_cache().await;
    let otp = otp_service(&running);

    let first = otp
        .issue(
            "email_verify",
            "alice@example.com",
            OtpIssueOptions::new()
                .with_ttl(Duration::from_secs(60))
                .with_cooldown(Duration::from_millis(80))
                .with_max_attempts(3),
        )
        .await
        .unwrap();

    match otp
        .issue(
            "email_verify",
            "alice@example.com",
            OtpIssueOptions::new().with_cooldown(Duration::from_millis(80)),
        )
        .await
    {
        Err(OtpError::Cooldown { retry_after }) => {
            assert!(retry_after > Duration::ZERO);
            assert!(retry_after <= Duration::from_millis(80));
        }
        other => panic!("expected Cooldown, got {other:?}"),
    }
    assert_eq!(otp.metrics().issue_cooldown_total(), 1);

    // 消耗一次失败计数后等待冷却过期再重新签发，应重置计数并使旧码立即失效。
    assert!(matches!(
        otp.verify("email_verify", "alice@example.com", "000000")
            .await,
        Err(OtpError::InvalidCode {
            remaining_attempts: 2
        })
    ));

    let deadline = Instant::now() + STORAGE_SETTLE;
    let second = loop {
        match otp
            .issue(
                "email_verify",
                "alice@example.com",
                OtpIssueOptions::new()
                    .with_ttl(Duration::from_secs(60))
                    .with_cooldown(Duration::ZERO)
                    .with_max_attempts(3),
            )
            .await
        {
            Ok(issued) => break issued,
            Err(OtpError::Cooldown { .. }) => {
                assert!(Instant::now() < deadline, "cooldown never elapsed");
                tokio::time::sleep(Duration::from_millis(15)).await;
            }
            Err(error) => panic!("unexpected reissue error: {error:?}"),
        }
    };

    let status = otp
        .inspect("email_verify", "alice@example.com")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(status.attempts, 0);

    if first.code != second.code {
        assert!(matches!(
            otp.verify("email_verify", "alice@example.com", &first.code)
                .await,
            Err(OtpError::InvalidCode {
                remaining_attempts: 2
            })
        ));
    }
    assert!(
        otp.verify("email_verify", "alice@example.com", &second.code)
            .await
            .is_ok()
    );
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn exceeding_max_attempts_deletes_record_and_locks_out_correct_code() {
    let mut running = boot_with_cache().await;
    let otp = otp_service(&running);

    let issued = otp
        .issue(
            "reset_password",
            "user:99",
            OtpIssueOptions::new()
                .with_cooldown(Duration::ZERO)
                .with_max_attempts(3),
        )
        .await
        .unwrap();
    let wrong = if issued.code == "123456" {
        "654321"
    } else {
        "123456"
    };

    assert!(matches!(
        otp.verify("reset_password", "user:99", wrong).await,
        Err(OtpError::InvalidCode {
            remaining_attempts: 2
        })
    ));
    assert!(matches!(
        otp.verify("reset_password", "user:99", wrong).await,
        Err(OtpError::InvalidCode {
            remaining_attempts: 1
        })
    ));
    assert!(matches!(
        otp.verify("reset_password", "user:99", wrong).await,
        Err(OtpError::Locked)
    ));
    assert!(matches!(
        otp.verify("reset_password", "user:99", &issued.code).await,
        Err(OtpError::NotFound)
    ));
    assert_eq!(otp.metrics().verify_lock_total(), 1);
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn case_insensitive_option_applies_to_codes_but_never_to_url_tokens() {
    let mut running = boot_with_cache().await;
    let otp = otp_service(&running);

    let upper = otp
        .issue(
            "invite",
            "team:1",
            OtpIssueOptions::new()
                .with_cooldown(Duration::ZERO)
                .with_format(OtpFormat::alphanumeric_upper(8))
                .with_case_insensitive(true),
        )
        .await
        .unwrap();
    assert!(
        otp.verify("invite", "team:1", &upper.code.to_ascii_lowercase())
            .await
            .is_ok()
    );

    let sensitive = otp
        .issue(
            "invite",
            "team:2",
            OtpIssueOptions::new()
                .with_cooldown(Duration::ZERO)
                .with_format(OtpFormat::custom("ABCDEF", 8))
                .with_case_insensitive(false),
        )
        .await
        .unwrap();
    assert!(matches!(
        otp.verify("invite", "team:2", &sensitive.code.to_ascii_lowercase())
            .await,
        Err(OtpError::InvalidCode { .. })
    ));

    let token = otp
        .issue(
            "magic_link",
            "alice@example.com",
            OtpIssueOptions::new()
                .with_cooldown(Duration::ZERO)
                .with_format(OtpFormat::url_token(32))
                .with_case_insensitive(true),
        )
        .await
        .unwrap();
    let flipped: String = token
        .code
        .chars()
        .map(|ch| {
            if ch.is_ascii_lowercase() {
                ch.to_ascii_uppercase()
            } else if ch.is_ascii_uppercase() {
                ch.to_ascii_lowercase()
            } else {
                ch
            }
        })
        .collect();
    if flipped != token.code {
        assert!(matches!(
            otp.verify("magic_link", "alice@example.com", &flipped)
                .await,
            Err(OtpError::InvalidCode { .. })
        ));
    }
    assert!(
        otp.verify("magic_link", "alice@example.com", &token.code)
            .await
            .is_ok()
    );
    running.shutdown().await.unwrap();
}
