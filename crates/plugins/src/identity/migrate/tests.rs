//! 存量旧 Fly 5 表、旧 OAuth 表与旧 Passkey 表迁移单测（SQLite）。

use super::{
    LegacyFlyMigrateOptions, LegacyFlyTables, detect_legacy_fly, migrate_legacy_fly,
    migrate_legacy_oauth_identities, migrate_legacy_passkeys,
};
use crate::identity::config::IdentityConfig;
use crate::identity::error::IdentityError;
use crate::identity::factors::password::PasswordFactor;
use crate::identity::model::{
    CredentialStatus, CredentialType, IdentityType, PasskeyMeta, TotpMeta, UserStatus,
};
use crate::identity::store::sql::{IdentitySchemaOptions, SqlIdentityStore};
use crate::identity::store::{IdentityStore, IdentityTables, TenancyStore};
use crate::identity::tests::TestIdentityHarness;
use crate::identity::types::{IssueSessionOptions, LoginOutcome, PasswordLoginRequest};
use kxed_core::SecretString;
use sea_orm::{ConnectionTrait, Database, DbBackend, Statement};
use std::sync::Arc;

async fn seed_legacy_fly(db: &sea_orm::DatabaseConnection) {
    for ddl in [
        "CREATE TABLE app_tenants (id VARCHAR(191) NOT NULL PRIMARY KEY, name VARCHAR(255) NOT NULL)",
        "CREATE TABLE app_users (\
            id BIGINT NOT NULL PRIMARY KEY, \
            username VARCHAR(191) NOT NULL UNIQUE, \
            display_name VARCHAR(255) NOT NULL, \
            password_hash TEXT NOT NULL, \
            stamp VARCHAR(255) NOT NULL, \
            disabled INTEGER NOT NULL, \
            must_change_password INTEGER NOT NULL DEFAULT 0, \
            challenge_failures BIGINT NOT NULL, \
            challenge_window BIGINT NOT NULL, \
            totp_secret TEXT NULL, \
            totp_pending TEXT NULL, \
            totp_pending_expires BIGINT NOT NULL, \
            totp_last_step BIGINT NOT NULL\
        )",
        "CREATE TABLE app_memberships (\
            user_id BIGINT NOT NULL, \
            tenant_id VARCHAR(191) NOT NULL, \
            role VARCHAR(255) NOT NULL, \
            PRIMARY KEY (user_id, tenant_id)\
        )",
        "CREATE TABLE app_login_limits (\
            bucket VARCHAR(191) NOT NULL PRIMARY KEY, \
            failures BIGINT NOT NULL, \
            window_start BIGINT NOT NULL\
        )",
        "CREATE TABLE app_recovery_codes (\
            id BIGINT NOT NULL PRIMARY KEY, \
            user_id BIGINT NOT NULL, \
            salt VARCHAR(255) NOT NULL, \
            code_hash VARCHAR(255) NOT NULL, \
            pending INTEGER NOT NULL\
        )",
    ] {
        db.execute_unprepared(ddl).await.unwrap();
    }
    for sql in [
        "INSERT INTO app_tenants VALUES ('t-alpha', 'Alpha Corp'), ('t-beta', 'Beta Lab')",
        "INSERT INTO app_users VALUES \
         (1001, 'Alice_Admin', 'Alice Display', '$argon2id$alice_hash', 'stamp-a', 0, 0, 0, 0, \
          'enc:totp-secret-1', 'enc:totp-pending-1', 1760500000, 58667000), \
         (1002, 'bob_ops', 'Bob Ops', '$argon2id$bob_hash', 'stamp-b', 1, 1, 0, 0, \
          NULL, NULL, 0, 0)",
        "INSERT INTO app_memberships VALUES (1001, 't-alpha', 'owner'), (1002, 't-beta', 'admin')",
        "INSERT INTO app_recovery_codes VALUES \
         (9001, 1001, 'aabbcc', '112233', 0), \
         (9002, 1001, 'ddeeff', '445566', 1)",
    ] {
        db.execute_unprepared(sql).await.unwrap();
    }
}

#[tokio::test]
async fn legacy_fly_detect_dry_run_lossless_migrate_and_idempotent_repeat() {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    seed_legacy_fly(&db).await;
    let tables = LegacyFlyTables::with_prefix("app").unwrap();

    // 自动探测旧 Fly 5 表。
    let probe = detect_legacy_fly(&db, &tables).await.unwrap();
    assert!(probe.is_legacy_fly);
    assert!(!probe.is_already_migrated);
    assert!(probe.has_legacy_tenants);
    assert!(probe.has_legacy_memberships);
    assert!(probe.has_recovery_codes);

    // dry_run 预检零写入。
    let dry_opts = LegacyFlyMigrateOptions {
        dry_run: true,
        ..Default::default()
    };
    let preview = migrate_legacy_fly(&db, &tables, &dry_opts).await.unwrap();
    assert!(preview.detected_legacy);
    assert!(preview.dry_run);
    assert_eq!(preview.users_migrated, 2);
    assert_eq!(preview.passwords_migrated, 2);
    assert_eq!(preview.totp_active_migrated, 1);
    assert_eq!(preview.totp_pending_migrated, 1);
    assert_eq!(preview.recovery_codes_migrated, 2);
    assert_eq!(preview.tenants_migrated, 2);
    assert_eq!(preview.memberships_migrated, 2);
    assert!(detect_legacy_fly(&db, &tables).await.unwrap().is_legacy_fly);

    // 正式拆迁。
    let real_opts = LegacyFlyMigrateOptions::default();
    let report = migrate_legacy_fly(&db, &tables, &real_opts).await.unwrap();
    assert!(report.detected_legacy);
    assert!(!report.dry_run);
    assert_eq!(report.users_migrated, 2);

    let store = SqlIdentityStore::new(db.clone(), tables.target.clone());
    let alice = store.find_user_by_id(1001).await.unwrap().unwrap();
    assert_eq!(alice.status, UserStatus::Active);
    assert_eq!(alice.security_stamp, "stamp-a");
    let bob = store.find_user_by_id(1002).await.unwrap().unwrap();
    assert_eq!(bob.status, UserStatus::Suspended);

    let alice_id = store
        .find_identity_by_key("global", &IdentityType::Username, "alice_admin")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(alice_id.user_id, 1001);
    assert_eq!(alice_id.identifier_raw.as_deref(), Some("Alice_Admin"));

    // 密码、TOTP、恢复码 100% 保留。
    let alice_creds = store
        .list_credentials_by_user(1001, None, None)
        .await
        .unwrap();
    let pwd = alice_creds
        .iter()
        .find(|c| c.credential_type == CredentialType::Password)
        .unwrap();
    assert_eq!(pwd.secret_hash.as_deref(), Some("$argon2id$alice_hash"));
    assert!(!pwd.is_must_rotate);
    let totp = alice_creds
        .iter()
        .find(|c| c.credential_type == CredentialType::Totp && c.status == CredentialStatus::Active)
        .unwrap();
    assert_eq!(totp.secret_enc.as_deref(), Some("enc:totp-secret-1"));
    let meta: TotpMeta = serde_json::from_str(totp.public_data_json.as_deref().unwrap()).unwrap();
    assert_eq!(meta.last_step, Some(58667000));
    let rcs: Vec<_> = alice_creds
        .iter()
        .filter(|c| c.credential_type == CredentialType::RecoveryCode)
        .collect();
    assert_eq!(rcs.len(), 2);
    assert_eq!(rcs[0].secret_hash.as_deref(), Some("aabbcc:112233"));
    assert_eq!(rcs[0].status, CredentialStatus::Active);
    assert_eq!(rcs[1].secret_hash.as_deref(), Some("ddeeff:445566"));
    assert_eq!(rcs[1].status, CredentialStatus::Pending);

    let bob_pwd = store
        .list_credentials_by_user(1002, Some(CredentialType::Password), None)
        .await
        .unwrap();
    assert!(bob_pwd[0].is_must_rotate);

    // 显示名完整落入 <p>_user_profiles 且含 9 列审计。
    let profile_row = db
        .query_one_raw(Statement::from_sql_and_values(
            DbBackend::Sqlite,
            "SELECT display_name, created_at, updated_at, deleted_at FROM app_user_profiles WHERE user_id = ?",
            [1001_i64.into()],
        ))
        .await
        .unwrap()
        .unwrap();
    let display_name: String = profile_row.try_get_by_index(0).unwrap();
    assert_eq!(display_name, "Alice Display");

    // 租户与成员关系 100% 保留。
    assert_eq!(
        store.find_tenant("t-alpha").await.unwrap().unwrap().name,
        "Alpha Corp"
    );
    let mem = store
        .find_active_membership("t-alpha", 1001)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(mem.role, "owner");

    // 重复执行幂等跳过。
    let repeat = migrate_legacy_fly(&db, &tables, &real_opts).await.unwrap();
    assert!(!repeat.detected_legacy);
    assert!(repeat.already_migrated);
    assert_eq!(repeat.users_migrated, 0);
}

#[tokio::test]
async fn legacy_fly_default_options_let_accounts_log_in_by_username() {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    seed_legacy_fly(&db).await;
    let hash = PasswordFactor::new(Default::default(), Default::default())
        .hash_password(&SecretString::from("LegacyAlice#2026".to_owned()))
        .unwrap();
    db.execute_raw(Statement::from_sql_and_values(
        DbBackend::Sqlite,
        "UPDATE app_users SET password_hash = ?, totp_secret = NULL, totp_pending = NULL \
         WHERE id = 1001",
        [hash.into()],
    ))
    .await
    .unwrap();
    let tables = LegacyFlyTables::with_prefix("app").unwrap();
    migrate_legacy_fly(&db, &tables, &LegacyFlyMigrateOptions::default())
        .await
        .unwrap();

    let store = SqlIdentityStore::new(db.clone(), tables.target.clone());
    let h = TestIdentityHarness::with_store_and_config(Arc::new(store), IdentityConfig::default());
    let login = h
        .service
        .login_with_password(PasswordLoginRequest {
            realm_id: "default".to_owned(),
            identity_type: IdentityType::Username,
            identifier: "alice_admin".to_owned(),
            scope_override: None,
            password: SecretString::from("LegacyAlice#2026".to_owned()),
            session: IssueSessionOptions::default(),
            risk: Default::default(),
        })
        .await
        .expect("migrated account logs in");
    assert!(matches!(login, LoginOutcome::Authenticated(_)));
}

#[tokio::test]
async fn legacy_fly_half_migrated_state_is_an_error() {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    seed_legacy_fly(&db).await;
    let tables = LegacyFlyTables::with_prefix("app").unwrap();

    // 依次停在改名之后、建空表之后。
    for ddl in [
        "ALTER TABLE app_users RENAME TO app_users_legacy_fly_bak",
        "CREATE TABLE app_users (id BIGINT NOT NULL PRIMARY KEY, realm_id VARCHAR(64) NOT NULL)",
    ] {
        db.execute_unprepared(ddl).await.unwrap();
        let err = migrate_legacy_fly(&db, &tables, &LegacyFlyMigrateOptions::default())
            .await
            .unwrap_err();
        assert!(matches!(err, IdentityError::Configuration(_)), "{err}");
    }
}

#[tokio::test]
async fn legacy_oauth_and_passkey_idempotent_import() {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    let target = IdentityTables::default();
    let store = SqlIdentityStore::new(db.clone(), target.clone());
    store
        .ensure_schema(&IdentitySchemaOptions::all())
        .await
        .unwrap();

    // 准备旧 OAuth 表与旧 Passkey 表。
    db.execute_unprepared(
        "CREATE TABLE kxed_oauth_identities (\
            id BIGINT NOT NULL PRIMARY KEY, \
            scope VARCHAR(128) NOT NULL DEFAULT '', \
            provider VARCHAR(64) NOT NULL, \
            external_sub VARCHAR(255) NOT NULL, \
            subject VARCHAR(255) NOT NULL, \
            email VARCHAR(320) NULL, \
            email_verified SMALLINT NOT NULL DEFAULT 0, \
            profile TEXT NOT NULL, \
            linked_at BIGINT NOT NULL\
        )",
    )
    .await
    .unwrap();
    db.execute_unprepared(
        "INSERT INTO kxed_oauth_identities VALUES \
         (1, '', 'google', 'g-sub-1', '1001', 'a@gmail.com', 1, '{\"name\":\"A\"}', 1760000100), \
         (2, 'corp', 'okta', 'o-sub-2', '1002', NULL, 0, '{}', 1760000200)",
    )
    .await
    .unwrap();

    let oauth_rep =
        migrate_legacy_oauth_identities(&db, "kxed_oauth_identities", &target, "default")
            .await
            .unwrap();
    assert_eq!(oauth_rep.migrated, 2);
    assert_eq!(oauth_rep.skipped_existing, 0);
    let g = store
        .find_identity_by_key("default", &IdentityType::Google, "g-sub-1")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(g.user_id, 1001);
    let o = store
        .find_identity_by_key("corp", &IdentityType::Oidc("okta".to_owned()), "o-sub-2")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(o.user_id, 1002);
    // 幂等重跑。
    let oauth_rep2 =
        migrate_legacy_oauth_identities(&db, "kxed_oauth_identities", &target, "default")
            .await
            .unwrap();
    assert_eq!(oauth_rep2.migrated, 0);
    assert_eq!(oauth_rep2.skipped_existing, 2);

    // 旧 Passkey 表导入。
    let hash = "a".repeat(64);
    db.execute_unprepared(
        "CREATE TABLE kxed_auth_passkeys (\
            id BIGINT NOT NULL PRIMARY KEY, \
            subject VARCHAR(255) NOT NULL, \
            credential_id_hash CHAR(64) NOT NULL, \
            credential_id_b64 VARCHAR(1400) NOT NULL, \
            passkey_json TEXT NOT NULL, \
            name VARCHAR(128) NOT NULL, \
            transports TEXT NOT NULL, \
            sign_count BIGINT NOT NULL DEFAULT 0, \
            created_at BIGINT NOT NULL, \
            last_used_at BIGINT NULL\
        )",
    )
    .await
    .unwrap();
    db.execute_unprepared(&format!(
        "INSERT INTO kxed_auth_passkeys VALUES \
         (501, '1001', '{hash}', 'AQID', '{{\"k\":1}}', 'YubiKey', '[\"usb\"]', 42, 1760000300, 1760000400)"
    ))
    .await
    .unwrap();

    let pk_rep = migrate_legacy_passkeys(&db, "kxed_auth_passkeys", &target)
        .await
        .unwrap();
    assert_eq!(pk_rep.migrated, 1);
    let pk = store
        .find_credential_by_lookup(CredentialType::Passkey, &hash)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(pk.id, 501);
    assert_eq!(pk.user_id, 1001);
    assert_eq!(pk.label.as_deref(), Some("YubiKey"));
    let meta: PasskeyMeta = serde_json::from_str(pk.public_data_json.as_deref().unwrap()).unwrap();
    assert_eq!(meta.sign_count, 42);
    assert_eq!(meta.credential_id_b64, "AQID");
    assert_eq!(meta.transports, vec!["usb".to_owned()]);
    // 幂等重跑。
    let pk_rep2 = migrate_legacy_passkeys(&db, "kxed_auth_passkeys", &target)
        .await
        .unwrap();
    assert_eq!(pk_rep2.migrated, 0);
    assert_eq!(pk_rep2.skipped_existing, 1);
}
