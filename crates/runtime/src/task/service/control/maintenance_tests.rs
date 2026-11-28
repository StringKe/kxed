use crate::task::service::{Maintenance, MaintenanceError, MaintenanceSnapshot};
use crate::task::{TaskService, TaskSettings};
use kxed_core::testing::EVENT_LIMIT;
use kxed_core::{AppErr, StatusCode};

#[tokio::test]
async fn maintenance_state_round_trips_and_does_not_pause_queues() {
    let service = TaskService::new(TaskSettings::default()).unwrap();
    assert_eq!(service.maintenance().await, Ok(None));
    let secret = "let-me-in-0123456789-0123456789-0";
    let down = Maintenance::new()
        .with_retry_after(60)
        .with_message("back at 10:00")
        .with_bypass_secret(secret)
        .unwrap();
    service.set_maintenance(Some(down.clone())).await.unwrap();
    let stored = service.maintenance().await.unwrap().unwrap();
    assert_eq!(stored, down);
    let token = Maintenance::bypass_token(secret);
    assert_eq!(
        stored.bypass_digest(),
        Some(*blake3::hash(&token).as_bytes())
    );
    assert!(!format!("{stored:?}").contains(secret));
    let oversized = Maintenance::new().with_message("x".repeat(2048));
    assert_eq!(
        service.set_maintenance(Some(oversized)).await,
        Err(MaintenanceError::MessageTooLarge)
    );
    let states = service.queue_states().await.unwrap();
    assert!(states.iter().all(|state| !state.paused));
    service.set_maintenance(None).await.unwrap();
    assert_eq!(service.maintenance().await, Ok(None));
    service.shutdown().await.unwrap();
}

/// 订阅方不读存储：写入方的 `set_maintenance` 经同一次控制行刷新发布到快照，清除后快照回到未维护。
#[tokio::test]
async fn the_maintenance_snapshot_follows_the_control_rows() {
    let service = TaskService::new(TaskSettings::default()).unwrap();
    let mut updates = service.maintenance_updates();
    let first = updates.wait_for(|snapshot| *snapshot != MaintenanceSnapshot::Unloaded);
    let first = tokio::time::timeout(EVENT_LIMIT, first).await.unwrap();
    assert_eq!(*first.unwrap(), MaintenanceSnapshot::Loaded(None));
    let down = Maintenance::new().with_message("upgrading");
    service.set_maintenance(Some(down.clone())).await.unwrap();
    assert_eq!(
        *updates.borrow_and_update(),
        MaintenanceSnapshot::Loaded(Some(down))
    );
    service.set_maintenance(None).await.unwrap();
    assert_eq!(*updates.borrow(), MaintenanceSnapshot::Loaded(None));
    service.shutdown().await.unwrap();
}

/// 放行入口在限流之外，口令只能是够长、不需要 URL 编码的词；不合规的口令写不进维护状态。
#[test]
fn bypass_secrets_must_be_long_url_safe_words() {
    let accepted = |secret: &str| Maintenance::new().with_bypass_secret(secret).is_ok();
    assert!(accepted("open-sesame_0123456789_0123456789"));
    assert!(accepted(&"a".repeat(128)));
    for refused in [
        "a".repeat(31),
        "a".repeat(129),
        "open sesame 0123456789 0123456789".to_owned(),
        "open/sesame/0123456789/0123456789".to_owned(),
        "ÖffneDichSesam0123456-0123456789".to_owned(),
    ] {
        assert_eq!(
            Maintenance::new().with_bypass_secret(&refused),
            Err(MaintenanceError::InvalidBypassSecret),
            "{refused}"
        );
    }
}

/// 生成的口令本身合规，两次生成不同。
#[test]
fn generated_bypass_secrets_are_valid_and_distinct() {
    let first = Maintenance::generate_bypass_secret();
    let second = Maintenance::generate_bypass_secret();
    assert_eq!(first.len(), 64);
    assert!(
        first.bytes().all(|byte| byte.is_ascii_hexdigit()),
        "{first}"
    );
    assert_ne!(first, second);
    assert!(Maintenance::new().with_bypass_secret(&first).is_ok());
}

#[test]
fn invalid_maintenance_input_is_a_bad_request() {
    for invalid in [
        MaintenanceError::InvalidBypassSecret,
        MaintenanceError::MessageTooLarge,
    ] {
        let error = AppErr::from(invalid);
        assert_eq!(error.status(), StatusCode::BAD_REQUEST);
        assert_eq!(error.code(), Some("maintenance_invalid"));
    }
    let timeout = AppErr::from(MaintenanceError::Timeout);
    assert_eq!(
        timeout,
        AppErr::from(crate::task::TaskControlError::Timeout)
    );
}
