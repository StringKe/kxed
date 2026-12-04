use super::support::{boot_with_cache, otp_service};
use crate::otp::{OtpError, OtpIssueOptions};
use std::time::Duration;

/// INV-01 反例：`decide_verify` 在 `Locked` 时直接删除记录并抹除 `cooldown_until_ms`，导致冷却期内可立即重发。
#[tokio::test]
async fn counterexample_locked_deletes_cooldown_and_bypasses_reissue_cooldown() {
    let mut running = boot_with_cache().await;
    let otp = otp_service(&running);
    let options = OtpIssueOptions::new()
        .with_ttl(Duration::from_secs(300))
        .with_cooldown(Duration::from_secs(60))
        .with_max_attempts(3);

    let first = otp.issue("login", "victim@example.com", options.clone()).await.unwrap();

    // 正常冷却期内重发必须被拒绝。
    assert!(matches!(
        otp.issue("login", "victim@example.com", options.clone()).await,
        Err(OtpError::Cooldown { .. })
    ));

    // 攻击者用错误验证码耗尽 max_attempts 触发 Locked（删除底层记录）。
    let wrong = if first.code == "000000" { "111111" } else { "000000" };
    for attempt in 0..2 {
        let res = otp.verify("login", "victim@example.com", wrong).await;
        assert!(matches!(res, Err(OtpError::InvalidCode { .. })), "attempt {attempt}");
    }
    assert!(matches!(
        otp.verify("login", "victim@example.com", wrong).await,
        Err(OtpError::Locked)
    ));

    // 反例证成：尽管 60s 冷却期远未结束，紧接着重发直接成功绕过冷却限制。
    let bypassed = otp.issue("login", "victim@example.com", options).await;
    assert!(
        bypassed.is_ok(),
        "expected counterexample: Locked deletes cooldown_until_ms and allows immediate reissue"
    );
    running.shutdown().await.unwrap();
}
