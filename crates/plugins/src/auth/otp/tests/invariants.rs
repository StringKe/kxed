use super::support::{boot_with_cache, otp_service};
use crate::auth::otp::{OtpError, OtpIssueOptions};
use std::time::Duration;

/// INV-01 回归保护：验证达到 `max_attempts` 触发 `Locked` 后，冷却期内仍拒绝重发且原验证码已作废。
#[tokio::test]
async fn locked_preserves_cooldown_and_invalidates_code() {
    let mut running = boot_with_cache().await;
    let otp = otp_service(&running);
    for max in 1..=5 {
        let recipient = format!("test-{max}@example.com");
        let options = OtpIssueOptions::new()
            .with_ttl(Duration::from_secs(300))
            .with_cooldown(Duration::from_secs(60))
            .with_max_attempts(max);

        let first = otp
            .issue("login", &recipient, options.clone())
            .await
            .unwrap();

        assert!(matches!(
            otp.issue("login", &recipient, options.clone()).await,
            Err(OtpError::Cooldown { .. })
        ));

        let wrong = if first.code == "000000" {
            "111111"
        } else {
            "000000"
        };
        for attempt in 1..max {
            let res = otp.verify("login", &recipient, wrong).await;
            assert!(
                matches!(res, Err(OtpError::InvalidCode { .. })),
                "attempt {attempt}"
            );
        }
        assert!(matches!(
            otp.verify("login", &recipient, wrong).await,
            Err(OtpError::Locked)
        ));

        // 原码即便正确也已作废，且不再重复计入锁定次数。
        assert!(matches!(
            otp.verify("login", &recipient, &first.code).await,
            Err(OtpError::NotFound)
        ));
        assert_eq!(otp.metrics().verify_lock_total(), u64::from(max));

        // 冷却期内重发仍被拒绝，无法借刷错绕过冷却限制。
        assert!(matches!(
            otp.issue("login", &recipient, options).await,
            Err(OtpError::Cooldown { .. })
        ));
    }
    running.shutdown().await.unwrap();
}
