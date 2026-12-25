use super::support::{AuditMemoryStore, boot_with_cache, boot_with_config, otp_service};
use crate::auth::otp::{MAX_METADATA_BYTES, OtpError, OtpFormat, OtpIssueOptions, OtpPlugin};
use crate::cache::CachePlugin;
use kxed_core::testing::{PluginHarness, STORAGE_SETTLE};
use kxed_core::{AppErr, CallFailure, StatusCode};
use serde_json::json;
use std::time::{Duration, Instant};

#[tokio::test]
async fn revoke_and_expiry_invalidate_codes_cleanly() {
    let mut running = boot_with_cache().await;
    let otp = otp_service(&running);

    let revocable = otp
        .issue("bind_phone", "user:7", OtpIssueOptions::new())
        .await
        .unwrap();
    otp.revoke("bind_phone", "user:7").await.unwrap();
    assert!(matches!(
        otp.verify("bind_phone", "user:7", &revocable.code).await,
        Err(OtpError::NotFound)
    ));
    assert_eq!(otp.metrics().revoke_total(), 1);

    let short = otp
        .issue(
            "short_code",
            "user:8",
            OtpIssueOptions::new()
                .with_ttl(Duration::from_millis(30))
                .with_cooldown(Duration::from_secs(5)),
        )
        .await
        .unwrap();
    let deadline = Instant::now() + STORAGE_SETTLE;
    while otp
        .inspect("short_code", "user:8")
        .await
        .unwrap()
        .is_some_and(|status| status.remaining_ttl > Duration::ZERO)
    {
        assert!(Instant::now() < deadline, "short code never expired");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(matches!(
        otp.verify("short_code", "user:8", &short.code).await,
        Err(OtpError::Expired)
    ));
    assert!(matches!(
        otp.issue("short_code", "user:8", OtpIssueOptions::new())
            .await,
        Err(OtpError::Cooldown { .. })
    ));
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn custom_store_works_without_cache_plugin_and_never_stores_plaintext() {
    let store = AuditMemoryStore::new();
    let mut running = PluginHarness::new()
        .plugin(OtpPlugin::new().with_store(store.clone()))
        .boot()
        .await
        .expect("custom store otp plugin boots without cache plugin");
    let otp = otp_service(&running);

    let issued = otp
        .issue(
            "audit_login",
            "secret-phone-13800138000",
            OtpIssueOptions::new().with_format(OtpFormat::alphanumeric_upper(10)),
        )
        .await
        .unwrap();

    let records = store.snapshot_records();
    assert_eq!(records.len(), 1);
    let (raw_key, record) = records.iter().next().unwrap();
    assert!(!raw_key.contains("secret-phone-13800138000"));
    assert_ne!(record.code_hash, issued.code);
    assert!(!record.code_hash.contains(&issued.code));
    assert!(!format!("{record:?}").contains(&record.code_hash));

    assert!(
        otp.verify("audit_login", "secret-phone-13800138000", &issued.code)
            .await
            .is_ok()
    );
    assert!(store.snapshot_records().is_empty());
    assert!(!store.recorded_operations().is_empty());
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn config_overrides_and_invalid_inputs_are_enforced() {
    let mut running = boot_with_config(json!({
        "key_prefix": "custom:otp",
        "default_lifetime": "2m",
        "default_cooldown": "0s",
        "default_max_attempts": 2,
        "default_code_len": 8
    }))
    .await;
    let otp = otp_service(&running);
    assert_eq!(otp.config().key_prefix, "custom:otp");

    let issued = otp
        .issue("login", "user:100", OtpIssueOptions::new())
        .await
        .unwrap();
    assert_eq!(issued.code.len(), 8);
    assert_eq!(issued.max_attempts, 2);

    let huge_metadata = json!({ "blob": "x".repeat(MAX_METADATA_BYTES + 1) });
    assert!(matches!(
        otp.issue(
            "login",
            "user:101",
            OtpIssueOptions::new().with_metadata(huge_metadata),
        )
        .await,
        Err(OtpError::InvalidInput { .. })
    ));

    assert!(matches!(
        otp.issue("bad purpose", "user:101", OtpIssueOptions::new())
            .await,
        Err(OtpError::InvalidInput { .. })
    ));
    assert!(matches!(
        otp.issue("login", "user:101\n", OtpIssueOptions::new())
            .await,
        Err(OtpError::InvalidInput { .. })
    ));
    running.shutdown().await.unwrap();

    let bad_boot = PluginHarness::new()
        .config_override("otp", json!({ "default_code_len": 2 }))
        .plugin(CachePlugin::new())
        .plugin(OtpPlugin::new())
        .boot()
        .await;
    assert!(bad_boot.is_err());

    assert_eq!(OtpError::Locked.code(), "otp_attempts_exhausted");
    let app_err: AppErr = OtpError::Cooldown {
        retry_after: Duration::from_secs(5),
    }
    .into();
    assert_eq!(app_err.status(), StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(app_err.code(), Some("otp_rate_limited"));
}

#[tokio::test]
async fn verify_treats_empty_and_malformed_codes_as_business_failure_not_invalid_input() {
    let mut running = PluginHarness::new()
        .plugin(CachePlugin::new())
        .plugin(OtpPlugin::new())
        .boot()
        .await
        .unwrap();
    let otp = otp_service(&running);

    // 无记录时空码返回 NotFound 而非 InvalidInput
    assert!(matches!(
        otp.verify("login", "nobody", "").await,
        Err(OtpError::NotFound)
    ));

    // 有记录时空码、含控制字符与超长码均返回 InvalidCode 直到 Locked，绝不返 InvalidInput
    let issued = otp
        .issue(
            "login",
            "user:empty",
            OtpIssueOptions::new().with_max_attempts(3),
        )
        .await
        .unwrap();
    assert!(matches!(
        otp.verify("login", "user:empty", "").await,
        Err(OtpError::InvalidCode {
            remaining_attempts: 2
        })
    ));
    assert!(matches!(
        otp.verify("login", "user:empty", "12\n34").await,
        Err(OtpError::InvalidCode {
            remaining_attempts: 1
        })
    ));
    assert!(matches!(
        otp.verify("login", "user:empty", &"9".repeat(300)).await,
        Err(OtpError::Locked)
    ));
    assert!(
        otp.verify("login", "user:empty", &issued.code)
            .await
            .is_err()
    );

    // 非法 purpose/target 仍属调用方参数错，返回 InvalidInput
    assert!(matches!(
        otp.verify("bad purpose", "user:empty", "123456").await,
        Err(OtpError::InvalidInput { .. })
    ));

    running.shutdown().await.unwrap();
}
