//! 真实本机 TiDB (`127.0.0.1:4100`) 存量旧表（旧 Fly 5 表 + OAuth + Passkey）无损升级端到端验证。

use super::{default_test_config, TestIdentityHarness};
use crate::identity::compat::AuditActorStamp;
use crate::identity::factors::PasswordFactor;
use crate::identity::migrate::{
    migrate_legacy_fly, migrate_legacy_oauth_identities, migrate_legacy_passkeys,
    LegacyFlyMigrateOptions, LegacyFlyTables,
};
use crate::identity::model::{CredentialStatus, CredentialType, IdentityType};
use crate::identity::store::sql::SqlIdentityStore;
use crate::identity::types::{IssueSessionOptions, LoginOutcome, PasswordLoginRequest};
use kxed_core::SecretString;
use sea_orm::{ConnectionTrait, Database, DbBackend, Statement};
use std::sync::Arc;

#[tokio::test]
#[ignore = "requires local TiDB 127.0.0.1:4100 or KXED_TEST_TIDB_URL"]
async fn tidb_legacy_fly_oauth_passkey_lossless_upgrade() {
    let base_url = std::env::var("KXED_TEST_TIDB_URL")
        .unwrap_or_else(|_| "mysql://root@127.0.0.1:4100".to_owned());
    let base = base_url.trim_end_matches('/');
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let db_name = format!("test_kxed_id_legacy_r{}_{ts}", std::process::id());
    assert!(db_name.starts_with("test_kxed_"));

    let admin = Database::connect(format!("{base}/mysql"))
        .await
        .expect("connect tidb admin");
    admin
        .execute_raw(Statement::from_string(
            DbBackend::MySql,
            format!("CREATE DATABASE `{db_name}` CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci"),
        ))
        .await
        .expect("create tidb temp db");
    let db = Database::connect(format!("{base}/{db_name}"))
        .await
        .expect("connect tidb temp db");

    let run = async {
        for ddl in [
            "CREATE TABLE leg_tenants (id VARCHAR(191) NOT NULL PRIMARY KEY, name VARCHAR(255) NOT NULL)",
            "CREATE TABLE leg_users (\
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
            "CREATE TABLE leg_memberships (\
                user_id BIGINT NOT NULL, \
                tenant_id VARCHAR(191) NOT NULL, \
                role VARCHAR(255) NOT NULL, \
                PRIMARY KEY (user_id, tenant_id)\
            )",
            "CREATE TABLE leg_login_limits (\
                bucket VARCHAR(191) NOT NULL PRIMARY KEY, \
                failures BIGINT NOT NULL, \
                window_start BIGINT NOT NULL\
            )",
            "CREATE TABLE leg_recovery_codes (\
                id BIGINT NOT NULL PRIMARY KEY, \
                user_id BIGINT NOT NULL, \
                salt VARCHAR(255) NOT NULL, \
                code_hash VARCHAR(255) NOT NULL, \
                pending INTEGER NOT NULL\
            )",
            "CREATE TABLE kxed_oauth_identities (\
                id BIGINT NOT NULL PRIMARY KEY, \
                scope VARCHAR(64) NOT NULL, \
                provider VARCHAR(64) NOT NULL, \
                external_sub VARCHAR(255) NOT NULL, \
                subject VARCHAR(128) NOT NULL, \
                email VARCHAR(255) NULL, \
                email_verified TINYINT(1) NOT NULL DEFAULT 0, \
                profile TEXT NOT NULL, \
                linked_at BIGINT NOT NULL\
            )",
            "CREATE TABLE kxed_auth_passkeys (\
                id BIGINT NOT NULL PRIMARY KEY, \
                subject VARCHAR(128) NOT NULL, \
                credential_id_hash VARCHAR(64) NOT NULL, \
                credential_id_b64 VARCHAR(255) NOT NULL, \
                passkey_json TEXT NOT NULL, \
                name VARCHAR(128) NOT NULL, \
                transports TEXT NOT NULL, \
                sign_count BIGINT NOT NULL, \
                created_at BIGINT NOT NULL, \
                last_used_at BIGINT NULL\
            )",
        ] {
            db.execute_unprepared(ddl).await.expect("create legacy table");
        }

        let pwd_factor = PasswordFactor::new(Default::default(), Default::default());
        let real_hash = pwd_factor
            .hash_password(&SecretString::from("LegacyAdmin#2026".to_owned()))
            .expect("hash legacy pwd");

        db.execute_raw(Statement::from_sql_and_values(
            DbBackend::MySql,
            "INSERT INTO leg_tenants VALUES ('t_root', 'Root Tenant')",
            [],
        ))
        .await
        .unwrap();
        db.execute_raw(Statement::from_sql_and_values(
            DbBackend::MySql,
            "INSERT INTO leg_users VALUES (2001, 'LegacyAlice', 'Alice', ?, 'stamp-legacy', 0, 0, 0, 0, NULL, NULL, 0, 0)",
            [real_hash.into()],
        ))
        .await
        .unwrap();
        db.execute_raw(Statement::from_sql_and_values(
            DbBackend::MySql,
            "INSERT INTO leg_memberships VALUES (2001, 't_root', 'owner')",
            [],
        ))
        .await
        .unwrap();
        db.execute_raw(Statement::from_sql_and_values(
            DbBackend::MySql,
            "INSERT INTO kxed_oauth_identities VALUES (3001, 'realm:admin', 'google', 'g-sub-2001', '2001', 'alice@legacy.test', 1, '{\"name\":\"Alice\"}', 1760000000)",
            [],
        ))
        .await
        .unwrap();
        let cred_hash = kxed_utils::crypto::sha256_hex(b"legacy-passkey-cred-1");
        db.execute_raw(Statement::from_sql_and_values(
            DbBackend::MySql,
            "INSERT INTO kxed_auth_passkeys VALUES (4001, '2001', ?, 'bGVnYWN5LXBhc3NrZXktY3JlZC0x', '{\"cred\":\"ok\"}', 'YubiKey 5', '[\"usb\"]', 12, 1760000000, NULL)",
            [cred_hash.into()],
        ))
        .await
        .unwrap();

        let tables = LegacyFlyTables::with_prefix("leg").unwrap();
        let opts = LegacyFlyMigrateOptions {
            realm_id: "admin".to_owned(),
            scope_key: "global".to_owned(),
            dry_run: false,
            actor: AuditActorStamp::system(),
        };
        let r1 = migrate_legacy_fly(&db, &tables, &opts)
            .await
            .expect("migrate fly on tidb");
        assert_eq!(r1.users_migrated, 1);
        assert_eq!(r1.passwords_migrated, 1);
        let r2 = migrate_legacy_fly(&db, &tables, &opts)
            .await
            .expect("idempotent repeat fly");
        assert!(r2.already_migrated);

        let store = SqlIdentityStore::new(db.clone(), tables.target.clone());
        let oa1 = migrate_legacy_oauth_identities(
            &db,
            "kxed_oauth_identities",
            &tables.target,
            "realm:admin",
        )
        .await
        .expect("migrate oauth on tidb");
        assert_eq!(oa1.migrated, 1);
        let oa2 = migrate_legacy_oauth_identities(
            &db,
            "kxed_oauth_identities",
            &tables.target,
            "realm:admin",
        )
        .await
        .expect("idempotent oauth");
        assert_eq!(oa2.skipped_existing, 1);

        let pk1 = migrate_legacy_passkeys(&db, "kxed_auth_passkeys", &tables.target)
            .await
            .expect("migrate passkey on tidb");
        assert_eq!(pk1.migrated, 1);
        let pk2 = migrate_legacy_passkeys(&db, "kxed_auth_passkeys", &tables.target)
            .await
            .expect("idempotent passkey");
        assert_eq!(pk2.skipped_existing, 1);

        // 端到端验证：迁移后的用户可直接用原密码经 IdentityService 登录成功。
        let h = TestIdentityHarness::with_store_and_config(
            Arc::new(store.clone()),
            default_test_config(),
        );
        let login = h
            .service
            .login_with_password(PasswordLoginRequest {
                realm_id: "admin".to_owned(),
                identity_type: IdentityType::Username,
                identifier: "legacyalice".to_owned(),
                scope_override: None,
                password: SecretString::from("LegacyAdmin#2026".to_owned()),
                session: IssueSessionOptions::default(),
                risk: Default::default(),
            })
            .await
            .expect("migrated user logs in with original password");
        assert!(matches!(login, LoginOutcome::Authenticated(_)));

        let pks = h
            .store
            .list_credentials_by_user(
                2001,
                Some(CredentialType::Passkey),
                Some(CredentialStatus::Active),
            )
            .await
            .unwrap();
        assert_eq!(pks.len(), 1);
        assert!(pks[0].lookup_hash.is_some());
    };

    let res = futures_util::FutureExt::catch_unwind(std::panic::AssertUnwindSafe(run)).await;
    let _ = db.close().await;
    let _ = admin
        .execute_raw(Statement::from_string(
            DbBackend::MySql,
            format!("DROP DATABASE IF EXISTS `{db_name}`"),
        ))
        .await;
    let _ = admin.close().await;
    if let Err(payload) = res {
        std::panic::resume_unwind(payload);
    }
}
