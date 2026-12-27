use super::{default_test_config, shared_clock_guard, test_keyring};
use crate::identity::compat::UtcTimestamp;
use crate::identity::model::{SessionKind, User, UserKind, UserSession, UserStatus};
use crate::identity::service::IdentityService;
use crate::identity::store::{MemoryIdentityStore, SharedIdentityStore};
use std::sync::Arc;
use std::time::Duration;

fn old_guest(id: i64, public_id: &str, created_at: UtcTimestamp) -> User {
    User {
        id,
        realm_id: "member".to_owned(),
        public_id: public_id.to_owned(),
        kind: UserKind::Guest,
        status: UserStatus::Active,
        status_reason: None,
        merged_into_user_id: None,
        security_stamp: "stamp".to_owned(),
        revoked_before_at: None,
        preferred_locale: None,
        timezone: None,
        erased_at: None,
        lock_version: 0,
        created_at,
        created_by_id: None,
        created_by_type: None,
        updated_at: created_at,
        updated_by_id: None,
        updated_by_type: None,
        deleted_at: None,
        deleted_by_id: None,
        deleted_by_type: None,
    }
}

fn guest_session(
    id: i64,
    user_id: i64,
    created_at: UtcTimestamp,
    expires_at: UtcTimestamp,
    revoked_at: Option<UtcTimestamp>,
) -> UserSession {
    UserSession {
        id,
        user_id,
        realm_id: "member".to_owned(),
        session_kind: SessionKind::Web,
        token_hash: format!("hash-{id}"),
        device_id: None,
        device_name: None,
        impersonator_user_id: None,
        tenant_id: None,
        amr: Vec::new(),
        active_single_device_key: None,
        last_seen_ip: None,
        last_seen_at: created_at,
        expires_at,
        absolute_expires_at: expires_at,
        revoked_at,
        revoked_reason: None,
        created_at,
    }
}

async fn assert_purge_keeps_active_session_guest(store: SharedIdentityStore) {
    let now = UtcTimestamp::now();
    let old = now.checked_sub(Duration::from_secs(40 * 86_400));
    let future = now.checked_add(Duration::from_secs(30 * 86_400));
    let expired = now.checked_sub(Duration::from_secs(3_600));

    store
        .insert_user(old_guest(101, "guest-active", old))
        .await
        .expect("insert active guest");
    store
        .insert_session(guest_session(201, 101, old, future, None))
        .await
        .expect("insert active session");

    store
        .insert_user(old_guest(102, "guest-expired-session", old))
        .await
        .expect("insert expired-session guest");
    store
        .insert_session(guest_session(202, 102, old, expired, None))
        .await
        .expect("insert expired session");

    store
        .insert_user(old_guest(103, "guest-revoked-session", old))
        .await
        .expect("insert revoked-session guest");
    store
        .insert_session(guest_session(203, 103, old, future, Some(now)))
        .await
        .expect("insert revoked session");

    let mut cfg = default_test_config();
    cfg.policy
        .realms
        .get_mut("member")
        .unwrap()
        .sessions
        .as_mut()
        .unwrap()
        .guest
        .expire_cleanup_days = 0;
    let keyring = test_keyring(&[7u8; 32]);
    let disabled_svc = IdentityService::new(Arc::clone(&store), cfg, keyring.clone()).unwrap();
    assert_eq!(
        disabled_svc
            .purge_expired_guests("member", 100)
            .await
            .unwrap(),
        0,
        "expire_cleanup_days == 0 must disable guest purging"
    );
    assert!(store.find_user_by_id(102).await.unwrap().is_some());

    let mut enabled_cfg = default_test_config();
    enabled_cfg
        .policy
        .realms
        .get_mut("member")
        .unwrap()
        .sessions
        .as_mut()
        .unwrap()
        .guest
        .expire_cleanup_days = 30;
    let enabled_svc = IdentityService::new(Arc::clone(&store), enabled_cfg, keyring).unwrap();
    let purged = enabled_svc
        .purge_expired_guests("member", 100)
        .await
        .unwrap();
    assert_eq!(purged, 2);
    assert!(
        store.find_user_by_id(101).await.unwrap().is_some(),
        "guest with active unexpired session must not be purged"
    );
    assert!(store.find_user_by_id(102).await.unwrap().is_none());
    assert!(store.find_user_by_id(103).await.unwrap().is_none());
}

#[tokio::test]
async fn memory_purge_expired_guests_skips_active_sessions_and_zero_days() {
    let _guard = shared_clock_guard().await;
    assert_purge_keeps_active_session_guest(Arc::new(MemoryIdentityStore::new())).await;
}

#[cfg(feature = "seaorm-sqlite")]
#[tokio::test]
async fn sqlite_purge_expired_guests_skips_active_sessions_and_zero_days() {
    let _guard = shared_clock_guard().await;
    let db = sea_orm::Database::connect("sqlite::memory:").await.unwrap();
    let tables = crate::identity::store::IdentityTables::with_prefix("gp").unwrap();
    let sql = crate::identity::store::sql::SqlIdentityStore::new(db, tables);
    sql.ensure_schema(&crate::identity::store::sql::IdentitySchemaOptions::default())
        .await
        .unwrap();
    assert_purge_keeps_active_session_guest(Arc::new(sql)).await;
}
