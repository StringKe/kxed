//! `SqlIdentityStore` 跨方言 DDL 审计与 SQLite 四核心表全链路单测。

use super::ts;
use crate::identity::compat::AuditActorStamp;
use crate::identity::error::IdentityError;
use crate::identity::model::{
    CredentialStatus, CredentialType, IdentityStatus, IdentityType, SessionKind, User,
    UserCredential, UserIdentity, UserKind, UserSession, UserStatus,
};
use crate::identity::store::sql::{IdentitySchemaOptions, SqlIdentityStore, create_statements};
use crate::identity::store::{IdentityStore, IdentityTables, UserSortBy};
use crate::seaorm::SqlDialect;
use sea_orm::{ConnectionTrait, Database};

fn mk_user(id: i64, realm: &str, public_id: &str, kind: UserKind) -> User {
    let now = ts(1_760_000_000 + id);
    User {
        id,
        realm_id: realm.to_owned(),
        public_id: public_id.to_owned(),
        kind,
        status: UserStatus::Active,
        status_reason: None,
        merged_into_user_id: None,
        security_stamp: format!("stamp-{id}"),
        revoked_before_at: None,
        preferred_locale: Some("zh-CN".to_owned()),
        timezone: Some("Asia/Dubai".to_owned()),
        erased_at: None,
        lock_version: 0,
        created_at: now,
        created_by_id: Some(1),
        created_by_type: Some("employee".to_owned()),
        updated_at: now,
        updated_by_id: Some(1),
        updated_by_type: Some("employee".to_owned()),
        deleted_at: None,
        deleted_by_id: None,
        deleted_by_type: None,
    }
}

fn mk_identity(
    id: i64,
    user_id: i64,
    key: Option<&str>,
    slot: Option<&str>,
    erased_lock: Option<&str>,
    erased_hash: Option<&str>,
) -> UserIdentity {
    let now = ts(1_760_000_100);
    UserIdentity {
        id,
        user_id,
        scope_key: "default".to_owned(),
        identity_type: IdentityType::Email,
        identifier_key: key.map(str::to_owned),
        identifier_raw: key.map(str::to_owned),
        erased_hash: erased_hash.map(str::to_owned),
        erased_lock_hash: erased_lock.map(str::to_owned),
        is_primary: true,
        verified_at: Some(now),
        verified_source: Some("email".to_owned()),
        status: IdentityStatus::Active,
        unbound_at: None,
        active_slot_key: slot.map(str::to_owned),
        meta_json: None,
        created_at: now,
        created_by_id: None,
        created_by_type: None,
        updated_at: now,
        updated_by_id: None,
        updated_by_type: None,
        deleted_at: None,
        deleted_by_id: None,
        deleted_by_type: None,
    }
}

fn mk_pwd(id: i64, user_id: i64, lookup_hash: Option<String>) -> UserCredential {
    let now = ts(1_760_000_200);
    UserCredential {
        id,
        user_id,
        credential_type: CredentialType::Password,
        label: None,
        key_prefix: None,
        secret_hash: Some("$argon2id$hash".to_owned()),
        secret_enc: None,
        public_data_json: None,
        status: CredentialStatus::Active,
        is_must_rotate: false,
        active_singleton_key: UserCredential::make_singleton_key(user_id, CredentialType::Password),
        lookup_hash,
        last_used_at: None,
        expires_at: None,
        revoked_at: None,
        created_at: now,
        created_by_id: None,
        created_by_type: None,
        updated_at: now,
        updated_by_id: None,
        updated_by_type: None,
        deleted_at: None,
        deleted_by_id: None,
        deleted_by_type: None,
    }
}

#[test]
fn ddl_satisfies_cross_dialect_and_mysql_tidb_hard_requirements() {
    let tables = IdentityTables::with_prefix("hub").unwrap();
    let opts = IdentitySchemaOptions::all().with_auth_events_tidb_ttl_days(180);

    let tidb_sql = create_statements(SqlDialect::TiDb, &tables, &opts).join("\n");
    assert!(
        tidb_sql
            .contains("ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci COMMENT='")
    );
    assert!(tidb_sql.contains("/*T![ttl] TTL = `occurred_at` + INTERVAL 180 DAY */"));
    assert!(tidb_sql.contains("DATETIME(6)"));
    for snippet in [
        "identifier_key VARCHAR(255) CHARACTER SET utf8mb4 COLLATE utf8mb4_bin",
        "erased_hash CHAR(64) CHARACTER SET ascii COLLATE ascii_bin",
        "erased_lock_hash CHAR(64) CHARACTER SET ascii COLLATE ascii_bin",
        "active_slot_key VARCHAR(128) CHARACTER SET ascii COLLATE ascii_bin",
        "active_singleton_key VARCHAR(128) CHARACTER SET ascii COLLATE ascii_bin",
        "lookup_hash CHAR(64) CHARACTER SET ascii COLLATE ascii_bin",
        "token_hash CHAR(64) CHARACTER SET ascii COLLATE ascii_bin",
        "device_id VARCHAR(128) CHARACTER SET ascii COLLATE ascii_bin",
        "active_single_device_key VARCHAR(160) CHARACTER SET ascii COLLATE ascii_bin",
        "active_membership_key VARCHAR(191) CHARACTER SET ascii COLLATE ascii_bin",
    ] {
        assert!(tidb_sql.contains(snippet), "missing: {snippet}");
    }
    assert!(!tidb_sql.to_ascii_uppercase().contains("AUTO_INCREMENT"));
    assert!(!tidb_sql.to_ascii_uppercase().contains("FOREIGN KEY"));
    assert!(!tidb_sql.contains("deleted_at)"));

    let mysql_sql = create_statements(SqlDialect::MySql, &tables, &opts).join("\n");
    assert!(!mysql_sql.contains("T![ttl]"));

    let pg_sql = create_statements(SqlDialect::Postgres, &tables, &opts).join("\n");
    assert!(pg_sql.contains("TIMESTAMPTZ(6)"));
    assert!(pg_sql.contains("CREATE UNIQUE INDEX IF NOT EXISTS uk_uid_scope_type_key"));

    let sqlite_sql = create_statements(SqlDialect::Sqlite, &tables, &opts).join("\n");
    assert!(sqlite_sql.contains("created_at TEXT NOT NULL"));
    assert!(!sqlite_sql.contains("CHARACTER SET"));
}

#[tokio::test]
async fn sqlite_core_crud_unique_locks_join_renew_and_purge() {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    let tables = IdentityTables::default();
    let store = SqlIdentityStore::new(db.clone(), tables.clone());
    let opts = IdentitySchemaOptions::all();
    store.ensure_schema(&opts).await.unwrap();
    store.ensure_schema(&opts).await.unwrap();
    store.ping().await.unwrap();

    // 验证显式列投影对业务新增扩展列零影响。
    db.execute_unprepared(&format!(
        "ALTER TABLE {} ADD COLUMN custom_vip_level INTEGER DEFAULT 0",
        tables.users
    ))
    .await
    .unwrap();

    let u1 = store
        .insert_user(mk_user(101, "main", "pub-101", UserKind::Member))
        .await
        .unwrap();
    let imp = store
        .insert_user(mk_user(102, "main", "pub-102", UserKind::Staff))
        .await
        .unwrap();
    assert!(matches!(
        store
            .insert_user(mk_user(103, "main", "pub-101", UserKind::Member))
            .await,
        Err(IdentityError::Conflict(_))
    ));
    assert_eq!(
        store
            .find_user_by_public_id("main", "pub-101")
            .await
            .unwrap(),
        Some(u1.clone())
    );

    let mut u1_edit = u1.clone();
    u1_edit.preferred_locale = Some("en-US".to_owned());
    assert_eq!(store.update_user(u1_edit).await.unwrap().lock_version, 1);
    assert!(matches!(
        store.update_user(u1).await,
        Err(IdentityError::Conflict(_))
    ));

    // 三把身份唯一锁验证。
    let slot = UserIdentity::make_active_slot_key(101, &IdentityType::Email);
    store
        .insert_identity(mk_identity(
            201,
            101,
            Some("alice@example.com"),
            Some(&slot),
            None,
            None,
        ))
        .await
        .unwrap();
    assert_eq!(
        store
            .insert_identity(mk_identity(
                202,
                102,
                Some("alice@example.com"),
                None,
                None,
                None,
            ))
            .await,
        Err(IdentityError::IdentityAlreadyBound)
    );
    assert!(matches!(
        store
            .insert_identity(mk_identity(
                203,
                101,
                Some("alice2@example.com"),
                Some(&slot),
                None,
                None,
            ))
            .await,
        Err(IdentityError::Conflict(_))
    ));
    let (lock_hash, erased_hash) = ("a".repeat(64), "b".repeat(64));
    store
        .insert_identity(mk_identity(
            204,
            102,
            None,
            None,
            Some(&lock_hash),
            Some(&erased_hash),
        ))
        .await
        .unwrap();
    assert!(matches!(
        store
            .insert_identity(mk_identity(205, 102, None, None, Some(&lock_hash), None))
            .await,
        Err(IdentityError::Conflict(_))
    ));
    let hits = store
        .find_identities_by_erased_hashes("default", &IdentityType::Email, &[erased_hash])
        .await
        .unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].id, 204);

    let page = store
        .list_users(
            Some("main"),
            Some("alice"),
            UserSortBy::IdentifierAsc,
            0,
            10,
        )
        .await
        .unwrap();
    assert_eq!((page.total, page.items[0].id), (1, 101));

    // 凭据 lookup_hash 硬不变量校验。
    assert!(matches!(
        store
            .insert_credential(mk_pwd(301, 101, Some("f".repeat(64))))
            .await,
        Err(IdentityError::Configuration(_))
    ));
    store
        .insert_credential(mk_pwd(301, 101, None))
        .await
        .unwrap();
    assert_eq!(
        store
            .force_rotate_passwords_in_realm("main", &AuditActorStamp::system())
            .await
            .unwrap(),
        1
    );
    assert!(
        store
            .find_credential_by_id(301)
            .await
            .unwrap()
            .unwrap()
            .is_must_rotate
    );

    // 会话单次 JOIN（含模拟操作人）、续期截断、切租户与分批清理。
    let (now, abs_exp) = (ts(1_760_000_200), ts(1_760_010_000));
    store
        .insert_session(UserSession {
            id: 401,
            user_id: 101,
            realm_id: "main".to_owned(),
            session_kind: SessionKind::Web,
            token_hash: "c".repeat(64),
            device_id: Some("dev-1".to_owned()),
            device_name: Some("Safari".to_owned()),
            impersonator_user_id: Some(imp.id),
            tenant_id: Some("t-old".to_owned()),
            amr: vec!["pwd".to_owned(), "totp".to_owned()],
            active_single_device_key: Some(UserSession::make_single_device_key(
                "main",
                SessionKind::Web,
                101,
            )),
            last_seen_ip: Some("10.0.0.1".to_owned()),
            last_seen_at: now,
            expires_at: ts(1_760_002_000),
            absolute_expires_at: abs_exp,
            revoked_at: None,
            revoked_reason: None,
            created_at: now,
        })
        .await
        .unwrap();
    let joined = store
        .find_session_with_user_by_token_hash(&"c".repeat(64))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        (joined.user.id, joined.impersonator.unwrap().id),
        (101, 102)
    );

    assert!(
        store
            .touch_and_renew_session(401, ts(1_760_099_999), ts(1_760_001_000), Some("10.0.0.2"))
            .await
            .unwrap()
    );
    let renewed = store.find_session_by_id(401).await.unwrap().unwrap();
    assert_eq!(renewed.expires_at, abs_exp);
    assert_eq!(renewed.last_seen_ip.as_deref(), Some("10.0.0.2"));

    assert!(store.switch_session_tenant(401, "t-new").await.unwrap());
    let switched = store.find_session_by_id(401).await.unwrap().unwrap();
    assert_eq!(
        (switched.tenant_id.as_deref(), switched.absolute_expires_at),
        (Some("t-new"), abs_exp)
    );

    assert!(
        store
            .revoke_session(401, "logout", ts(1_760_003_000))
            .await
            .unwrap()
    );
    assert!(
        !store
            .touch_and_renew_session(401, abs_exp, ts(1_760_004_000), None)
            .await
            .unwrap()
    );
    assert_eq!(
        store
            .purge_expired_sessions(ts(1_760_000_000), ts(1_760_005_000), 10)
            .await
            .unwrap(),
        1
    );

    store
        .insert_user(mk_user(501, "main", "guest-501", UserKind::Guest))
        .await
        .unwrap();
    assert_eq!(
        store
            .purge_expired_guests("main", ts(1_760_099_999), 10)
            .await
            .unwrap(),
        1
    );
    assert!(store.find_user_by_id(501).await.unwrap().is_none());
}
