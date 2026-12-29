use super::{default_test_config, shared_clock_guard, test_keyring};
use crate::identity::compat::{AuditActorStamp, UtcTimestamp};
use crate::identity::config::{IdentityConfig, RealmConfig, SessionPolicy};
use crate::identity::model::{SessionKind, User, UserKind, UserSession, UserStatus};
use crate::identity::plugin::IdentityPlugin;
use crate::identity::service::IdentityService;
use crate::identity::store::{MemoryIdentityStore, SharedIdentityStore};
use crate::identity::types::IssueApiKeyRequest;
use kxed_core::ProcessRole;
use kxed_core::testing::{EVENT_LIMIT, PluginHarness};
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

fn days_ago(days: u64) -> UtcTimestamp {
    UtcTimestamp::now().checked_sub(Duration::from_secs(days * 86_400))
}

async fn insert_guest(store: &SharedIdentityStore, id: i64, realm: &str, created_days_ago: u64) {
    let mut guest = old_guest(id, &format!("guest-{id}"), days_ago(created_days_ago));
    guest.realm_id = realm.to_owned();
    store.insert_user(guest).await.expect("insert guest");
}

async fn exists(store: &SharedIdentityStore, id: i64) -> bool {
    store.find_user_by_id(id).await.unwrap().is_some()
}

async fn assert_purge_uses_each_realms_own_days(store: SharedIdentityStore) {
    let mut cfg = default_test_config();
    for (realm, days) in [("member", 30), ("partner", 365), ("admin", 0)] {
        let policy = cfg.policy.realms.get_mut(realm).unwrap();
        policy.sessions.as_mut().unwrap().guest.expire_cleanup_days = days;
    }
    let svc = IdentityService::new(Arc::clone(&store), cfg, test_keyring(&[7u8; 32])).unwrap();
    for (id, realm, age) in [
        (301, "member", 40),
        (302, "member", 20),
        (303, "partner", 40),
        (304, "partner", 400),
        (305, "admin", 400),
    ] {
        insert_guest(&store, id, realm, age).await;
    }
    svc.issue_api_key(IssueApiKeyRequest {
        user_id: 301,
        label: "guest-key".to_owned(),
        abilities: vec!["read".to_owned()],
        tenant_id: None,
        ttl: Duration::from_secs(3600),
        allowed_cidrs: Vec::new(),
        rate_limit_per_min: None,
        on_behalf_of_allowed: false,
        actor: AuditActorStamp::system(),
    })
    .await
    .expect("issue guest key");

    assert_eq!(svc.purge_expired_guests("member", 100).await.unwrap(), 1);
    assert!(!exists(&store, 301).await);
    assert!(
        store
            .list_credentials_by_user(301, None, None)
            .await
            .unwrap()
            .is_empty(),
        "purging a guest must delete its credentials too"
    );
    for id in [302, 303, 304, 305] {
        assert!(exists(&store, id).await, "guest {id} must survive");
    }

    assert_eq!(svc.purge_expired_guests("partner", 100).await.unwrap(), 1);
    assert!(exists(&store, 303).await);
    assert!(!exists(&store, 304).await);

    assert_eq!(svc.purge_expired_guests("admin", 100).await.unwrap(), 0);
    assert!(exists(&store, 305).await);
}

async fn wait_until_purged(store: &SharedIdentityStore, id: i64) {
    tokio::time::timeout(EVENT_LIMIT, async {
        while exists(store, id).await {
            tokio::time::sleep(Duration::from_millis(15)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("identity-cleanup must purge guest {id}"));
}

async fn assert_cleanup_task_covers_configured_realms(store: SharedIdentityStore) {
    let mut cfg = IdentityConfig::default();
    cfg.policy.sessions.guest.expire_cleanup_days = 60;
    for (realm, days) in [("member", 30), ("partner", 0)] {
        let mut policy = RealmConfig::new(realm);
        let mut sessions = SessionPolicy::default();
        sessions.guest.expire_cleanup_days = days;
        policy.sessions = Some(sessions);
        cfg.policy.realms.insert(realm.to_owned(), policy);
    }
    for (id, realm, age) in [
        (401, "default", 70),
        (402, "default", 40),
        (403, "member", 40),
        (404, "partner", 400),
        (405, "unlisted", 400),
    ] {
        insert_guest(&store, id, realm, age).await;
    }

    let mut worker = PluginHarness::new()
        .state(ProcessRole::Worker)
        .plugin(
            IdentityPlugin::with_store(Arc::clone(&store))
                .with_config(cfg)
                .with_keyring(test_keyring(&[7u8; 32]))
                .without_routes()
                .with_cleanup_interval_for_test(Duration::from_millis(20)),
        )
        .boot()
        .await
        .unwrap();
    wait_until_purged(&store, 401).await;
    wait_until_purged(&store, 403).await;
    // 新插入的游客被清掉，说明此前至少有一轮已走完全部 Realm。
    insert_guest(&store, 406, "default", 70).await;
    wait_until_purged(&store, 406).await;
    for id in [402, 404, 405] {
        assert!(exists(&store, id).await, "guest {id} must survive");
    }
    worker.shutdown().await.unwrap();
}

#[tokio::test]
async fn memory_guest_purge_is_scoped_to_each_realm() {
    let _guard = shared_clock_guard().await;
    assert_purge_uses_each_realms_own_days(Arc::new(MemoryIdentityStore::new())).await;
    assert_cleanup_task_covers_configured_realms(Arc::new(MemoryIdentityStore::new())).await;
}

#[cfg(feature = "seaorm-sqlite")]
#[tokio::test]
async fn sqlite_guest_purge_is_scoped_to_each_realm() {
    use super::sql_and_tidb::new_sqlite_store;
    let _guard = shared_clock_guard().await;
    assert_purge_uses_each_realms_own_days(new_sqlite_store().await).await;
    assert_cleanup_task_covers_configured_realms(new_sqlite_store().await).await;
}
