//! 真实本机 TiDB (`127.0.0.1:4100`) 存量旧表（旧 Fly 5 表 + TOTP + 恢复码 + OAuth + Passkey）无损升级端到端验证。

use super::{TestIdentityHarness, default_test_config, test_keyring};
use crate::auth::{TotpSecret, hash_recovery_code, recovery_codes};
use crate::identity::compat::{AuditActorStamp, UtcTimestamp};
use crate::identity::config::PasskeyRealmConfig;
use crate::identity::factors::{
    OAuthCallbackInput, OAuthProviderProfile, PasskeyFinishLoginInput, PasswordFactor,
};
use crate::identity::migrate::{
    LegacyFlyMigrateOptions, LegacyFlyTables, migrate_legacy_fly, migrate_legacy_oauth_identities,
    migrate_legacy_passkeys,
};
use crate::identity::model::{CredentialStatus, CredentialType, IdentityType};
use crate::identity::store::sql::SqlIdentityStore;
use crate::identity::types::{IssueSessionOptions, LoginOutcome, PasswordLoginRequest};
use kxed_core::SecretString;
use kxed_core::crypto::Crypto;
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
            db.execute_unprepared(ddl)
                .await
                .expect("create legacy table");
        }

        // 真实造数：原密码 + 旧 Fly TotpVault Crypto("fly totp:2001") 20字节原始密钥 + 真实恢复码 + OAuth + Passkey。
        let pwd_factor = PasswordFactor::new(Default::default(), Default::default());
        let real_hash = pwd_factor
            .hash_password(&SecretString::from("LegacyAdmin#2026".to_owned()))
            .expect("hash legacy pwd");
        let keyring = test_keyring(b"kxed-identity-test-primary-key!!");
        let totp_secret = TotpSecret::generate().expect("totp secret");
        let legacy_totp_sealed = Crypto::new(keyring.current().clone())
            .encrypt("fly totp:2001", totp_secret.as_bytes())
            .expect("legacy fly totp encrypt");
        let raw_recovery = recovery_codes(1).expect("gen rc").remove(0);
        let rc_hashed = hash_recovery_code(&raw_recovery)
            .expect("hash rc")
            .expect("rc digest");
        let (rc_salt, rc_digest) = rc_hashed.split_once(':').expect("salt:hash");

        db.execute_raw(Statement::from_sql_and_values(
            DbBackend::MySql,
            "INSERT INTO leg_tenants VALUES ('t_root', 'Root Tenant')",
            [],
        ))
        .await
        .unwrap();
        db.execute_raw(Statement::from_sql_and_values(
            DbBackend::MySql,
            "INSERT INTO leg_users VALUES (2001, 'LegacyAlice', 'Alice', ?, 'stamp-legacy', 0, 0, 0, 0, ?, NULL, 0, 0)",
            [real_hash.into(), legacy_totp_sealed.clone().into()],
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
            "INSERT INTO leg_recovery_codes VALUES (9001, 2001, ?, ?, 0)",
            [rc_salt.into(), rc_digest.into()],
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
        assert_eq!(r1.totp_active_migrated, 1);
        assert_eq!(r1.recovery_codes_migrated, 1);
        assert!(
            migrate_legacy_fly(&db, &tables, &opts)
                .await
                .unwrap()
                .already_migrated
        );

        let store = SqlIdentityStore::new(db.clone(), tables.target.clone());
        assert_eq!(
            migrate_legacy_oauth_identities(
                &db,
                "kxed_oauth_identities",
                &tables.target,
                "realm:admin"
            )
            .await
            .unwrap()
            .migrated,
            1
        );
        assert_eq!(
            migrate_legacy_oauth_identities(
                &db,
                "kxed_oauth_identities",
                &tables.target,
                "realm:admin"
            )
            .await
            .unwrap()
            .skipped_existing,
            1
        );
        assert_eq!(
            migrate_legacy_passkeys(&db, "kxed_auth_passkeys", &tables.target)
                .await
                .unwrap()
                .migrated,
            1
        );
        assert_eq!(
            migrate_legacy_passkeys(&db, "kxed_auth_passkeys", &tables.target)
                .await
                .unwrap()
                .skipped_existing,
            1
        );

        let mut cfg = default_test_config();
        cfg.policy.realms.get_mut("admin").unwrap().passkey = Some(PasskeyRealmConfig {
            rp_id: "admin.example.test".to_owned(),
            rp_origin: "https://admin.example.test".to_owned(),
            rp_name: Some("Admin".to_owned()),
            allowed_origins: vec!["https://admin.example.test".to_owned()],
        });
        let h = TestIdentityHarness::with_store_and_config(Arc::new(store), cfg);

        // 1. 原密码 + 旧 Fly TOTP 二步登录端到端通过（密码命中返回 TOTP 挑战 -> 校验旧密文生成码签发会话）。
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
            .expect("migrated user triggers totp challenge");
        let LoginOutcome::Challenge {
            challenge_token, ..
        } = login
        else {
            panic!("expected TOTP challenge for migrated user with active TOTP");
        };
        let step_now = UtcTimestamp::now().as_unix_secs().div_euclid(30);
        let totp_code = totp_secret.code(step_now);
        let sess = h
            .service
            .complete_totp_challenge(&challenge_token, &totp_code, None)
            .await
            .expect("legacy Fly TOTP ciphertext must decrypt and verify seamlessly");
        assert_eq!(sess.user.id, 2001);

        // 2. 旧 Fly 恢复码验证通过且一次性消费。
        h.service
            .verify_totp_or_recovery_for_user(2001, &raw_recovery)
            .await
            .expect("legacy Fly recovery code must verify");
        assert!(
            h.service
                .verify_totp_or_recovery_for_user(2001, &raw_recovery)
                .await
                .is_err()
        );

        // 3. rekey-secrets 自动将旧 Fly TOTP 密文重加密升级为新 AAD 格式。
        let rekey = h
            .service
            .rekey_encrypted_secrets(100, &AuditActorStamp::system())
            .await
            .expect("rekey upgrades legacy Fly TOTP ciphertext");
        assert_eq!(rekey.rekeyed, 1);
        assert_eq!(rekey.unreadable, 0);
        let totp_after = h
            .store
            .list_credentials_by_user(
                2001,
                Some(CredentialType::Totp),
                Some(CredentialStatus::Active),
            )
            .await
            .unwrap();
        assert_ne!(
            totp_after[0].secret_enc.as_deref(),
            Some(legacy_totp_sealed.as_str())
        );

        // 4. 旧 OAuth 身份登录命中原 user_id=2001。
        let oa_start = h
            .service
            .oauth_factor()
            .begin_authorization("google", "admin", None, None)
            .unwrap();
        let oa_sess = h
            .service
            .complete_oauth_login(
                "google",
                OAuthCallbackInput {
                    state: oa_start.state,
                    csrf_cookie_value: Some(oa_start.csrf_cookie.value),
                    profile: OAuthProviderProfile {
                        identity_type: IdentityType::Google,
                        external_sub: "g-sub-2001".to_owned(),
                        email: Some("alice@legacy.test".to_owned()),
                        email_verified: true,
                        email_trusted_for_auto_link: true,
                        display_name: Some("Alice".to_owned()),
                        avatar_url: None,
                        meta_json: None,
                    },
                },
                IssueSessionOptions::default(),
                Default::default(),
            )
            .await
            .expect("migrated OAuth login hits original user_id");
        assert_eq!(oa_sess.user.id, 2001);

        // 5. 旧 Passkey 登录（sign_count 12 -> 13）命中原 user_id=2001。
        let pk_start = h.service.start_passkey_login("admin", None).await.unwrap();
        let pk_sess = h
            .service
            .finish_passkey_login(
                "admin",
                PasskeyFinishLoginInput {
                    challenge_id: pk_start.challenge_id,
                    credential_id_b64: "bGVnYWN5LXBhc3NrZXktY3JlZC0x".to_owned(),
                    new_sign_count: 13,
                    updated_passkey_json: None,
                },
                IssueSessionOptions::default(),
            )
            .await
            .expect("migrated Passkey login hits original user_id");
        assert_eq!(pk_sess.user.id, 2001);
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
