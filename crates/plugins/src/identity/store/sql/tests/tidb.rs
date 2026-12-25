//! 本机真实 TiDB (`127.0.0.1:4100`) 实测：`information_schema` 建表/注释/排序规则/TTL 审计与 CRUD。

use crate::identity::compat::UtcTimestamp;
use crate::identity::error::IdentityError;
use crate::identity::model::{
    CredentialStatus, CredentialType, IdentityStatus, IdentityType, MembershipRecord,
    MembershipStatus, SessionKind, TenantRecord, TenantStatus, User, UserCredential, UserIdentity,
    UserKind, UserSession, UserStatus,
};
use crate::identity::store::sql::{IdentitySchemaOptions, SqlIdentityStore};
use crate::identity::store::{IdentityStore, IdentityTables, TenancyStore};
use sea_orm::{ConnectionTrait, Database, DbBackend, Statement};
use std::collections::HashMap;
use std::time::{SystemTime, UNIX_EPOCH};

fn has_chinese(text: &str) -> bool {
    text.chars()
        .any(|ch| ('\u{4e00}'..='\u{9fff}').contains(&ch))
}

async fn run_tidb_audit(db: &sea_orm::DatabaseConnection, tables: &IdentityTables) {
    let store = SqlIdentityStore::new(db.clone(), tables.clone());
    let opts = IdentitySchemaOptions::all().with_auth_events_tidb_ttl_days(90);
    store.ensure_schema(&opts).await.unwrap();

    let all_tables = [
        tables.users.as_str(),
        tables.user_identities.as_str(),
        tables.user_credentials.as_str(),
        tables.user_sessions.as_str(),
        tables.user_auth_events.as_str(),
        tables.user_merges.as_str(),
        tables.tenants.as_str(),
        tables.memberships.as_str(),
        tables.tenant_invitations.as_str(),
    ];

    // 1. 审计表级 ENGINE、COLLATION 与中文 TABLE_COMMENT。
    for table in all_tables {
        let row = db
            .query_one_raw(Statement::from_sql_and_values(
                DbBackend::MySql,
                "SELECT ENGINE, TABLE_COLLATION, TABLE_COMMENT FROM information_schema.TABLES \
                 WHERE TABLE_SCHEMA = DATABASE() AND TABLE_NAME = ?",
                [table.into()],
            ))
            .await
            .unwrap()
            .unwrap_or_else(|| panic!("missing table {table}"));
        let engine: String = row.try_get_by_index(0).unwrap();
        let collation: String = row.try_get_by_index(1).unwrap();
        let comment: String = row.try_get_by_index(2).unwrap();
        assert_eq!(engine, "InnoDB", "{table}");
        assert_eq!(collation, "utf8mb4_unicode_ci", "{table}");
        assert!(has_chinese(&comment), "{table} comment: {comment:?}");
    }

    // 2. 验证 TiDB auth_events TTL 子句生效。
    let show_row = db
        .query_one_raw(Statement::from_string(
            DbBackend::MySql,
            format!("SHOW CREATE TABLE `{}`", tables.user_auth_events),
        ))
        .await
        .unwrap()
        .unwrap();
    let create_ddl: String = show_row.try_get_by_index(1).unwrap();
    assert!(
        create_ddl.contains("TTL=`occurred_at` + INTERVAL 90 DAY")
            || create_ddl.contains("TTL = `occurred_at` + INTERVAL 90 DAY"),
        "missing TiDB TTL in SHOW CREATE TABLE: {create_ddl}"
    );

    // 3. 审计全部列：零 AUTO_INCREMENT、DATETIME(6)、显式 utf8mb4_bin/ascii_bin 与 100% 中文注释。
    let (ui, uc, us, um, ti) = (
        tables.user_identities.as_str(),
        tables.user_credentials.as_str(),
        tables.user_sessions.as_str(),
        tables.memberships.as_str(),
        tables.tenant_invitations.as_str(),
    );
    let expected_collations: HashMap<(&str, &str), &str> = HashMap::from([
        ((ui, "identifier_key"), "utf8mb4_bin"),
        ((ui, "erased_hash"), "ascii_bin"),
        ((ui, "erased_lock_hash"), "ascii_bin"),
        ((ui, "active_slot_key"), "ascii_bin"),
        ((uc, "active_singleton_key"), "ascii_bin"),
        ((uc, "lookup_hash"), "ascii_bin"),
        ((us, "token_hash"), "ascii_bin"),
        ((us, "device_id"), "ascii_bin"),
        ((us, "active_single_device_key"), "ascii_bin"),
        ((um, "active_membership_key"), "ascii_bin"),
        ((ti, "identifier_key"), "utf8mb4_bin"),
        ((ti, "token_hash"), "ascii_bin"),
    ]);

    for table in all_tables {
        let cols = db
            .query_all_raw(Statement::from_sql_and_values(
                DbBackend::MySql,
                "SELECT COLUMN_NAME, COLUMN_TYPE, COLLATION_NAME, EXTRA, COLUMN_COMMENT \
                 FROM information_schema.COLUMNS \
                 WHERE TABLE_SCHEMA = DATABASE() AND TABLE_NAME = ?",
                [table.into()],
            ))
            .await
            .unwrap();
        assert!(!cols.is_empty(), "{table}");
        for row in cols {
            let name: String = row.try_get_by_index(0).unwrap();
            let col_type: String = row.try_get_by_index(1).unwrap();
            let collation: Option<String> = row.try_get_by_index(2).unwrap();
            let extra: String = row.try_get_by_index(3).unwrap();
            let comment: String = row.try_get_by_index(4).unwrap();
            assert!(
                !extra.to_ascii_lowercase().contains("auto_increment"),
                "{table}.{name} has AUTO_INCREMENT"
            );
            assert!(
                has_chinese(&comment),
                "{table}.{name} missing Chinese comment: {comment:?}"
            );
            if name.ends_with("_at") {
                assert_eq!(
                    col_type.to_ascii_lowercase(),
                    "datetime(6)",
                    "{table}.{name}"
                );
            }
            if let Some(&want) = expected_collations.get(&(table, name.as_str())) {
                assert_eq!(
                    collation.as_deref(),
                    Some(want),
                    "{table}.{name} collation mismatch"
                );
            }
        }
    }

    // 4. 审计全部非主键索引均带中文 INDEX_COMMENT，且全库零 FOREIGN KEY。
    for table in all_tables {
        let idxs = db
            .query_all_raw(Statement::from_sql_and_values(
                DbBackend::MySql,
                "SELECT INDEX_NAME, INDEX_COMMENT FROM information_schema.STATISTICS \
                 WHERE TABLE_SCHEMA = DATABASE() AND TABLE_NAME = ? AND SEQ_IN_INDEX = 1",
                [table.into()],
            ))
            .await
            .unwrap();
        for row in idxs {
            let name: String = row.try_get_by_index(0).unwrap();
            if name == "PRIMARY" {
                continue;
            }
            let comment: String = row.try_get_by_index(1).unwrap();
            assert!(
                has_chinese(&comment),
                "{table}.{name} missing Chinese index comment: {comment:?}"
            );
        }
    }
    let fk_row = db
        .query_one_raw(Statement::from_string(
            DbBackend::MySql,
            "SELECT COUNT(*) FROM information_schema.TABLE_CONSTRAINTS \
             WHERE TABLE_SCHEMA = DATABASE() AND CONSTRAINT_TYPE = 'FOREIGN KEY'"
                .to_owned(),
        ))
        .await
        .unwrap()
        .unwrap();
    let fk_count: i64 = fk_row.try_get_by_index(0).unwrap();
    assert_eq!(fk_count, 0, "must have zero physical FOREIGN KEY");

    // 4b. 审计全库零 `UNIQUE(..., deleted_at)` 索引，且 `user_identities` 零密码/密钥/令牌列。
    let uniq_deleted_count: i64 = db
        .query_one_raw(Statement::from_string(
            DbBackend::MySql,
            "SELECT COUNT(*) FROM information_schema.STATISTICS \
             WHERE TABLE_SCHEMA = DATABASE() AND NON_UNIQUE = 0 AND COLUMN_NAME = 'deleted_at'"
                .to_owned(),
        ))
        .await
        .unwrap()
        .unwrap()
        .try_get_by_index(0)
        .unwrap();
    assert_eq!(uniq_deleted_count, 0, "zero UNIQUE(..., deleted_at)");

    let secret_col_count: i64 = db
        .query_one_raw(Statement::from_sql_and_values(
            DbBackend::MySql,
            "SELECT COUNT(*) FROM information_schema.COLUMNS \
             WHERE TABLE_SCHEMA = DATABASE() AND TABLE_NAME = ? \
             AND COLUMN_NAME IN ('secret_hash','secret_enc','password_hash','token_hash','lookup_hash')",
            [tables.user_identities.as_str().into()],
        ))
        .await
        .unwrap()
        .unwrap()
        .try_get_by_index(0)
        .unwrap();
    assert_eq!(secret_col_count, 0, "user_identities zero secret cols");

    // 5. 清除表注释后重跑 ensure_schema，验证注释自动补齐且排序规则不丢失。
    db.execute_unprepared(&format!(
        "ALTER TABLE `{}` COMMENT = ''",
        tables.user_identities
    ))
    .await
    .unwrap();
    store.ensure_schema(&opts).await.unwrap();
    let repaired_comment: String = db
        .query_one_raw(Statement::from_sql_and_values(
            DbBackend::MySql,
            "SELECT TABLE_COMMENT FROM information_schema.TABLES \
             WHERE TABLE_SCHEMA = DATABASE() AND TABLE_NAME = ?",
            [tables.user_identities.as_str().into()],
        ))
        .await
        .unwrap()
        .unwrap()
        .try_get_by_index(0)
        .unwrap();
    assert!(has_chinese(&repaired_comment));

    // 6. 实测 CRUD、唯一锁 1062 映射、单次 JOIN、续期上限与多租户。
    let now = UtcTimestamp::from_unix_micros(1_760_100_000_654_321);
    let user = User {
        id: 1001,
        realm_id: "default".to_owned(),
        public_id: "u_1001".to_owned(),
        kind: UserKind::Member,
        status: UserStatus::Active,
        status_reason: None,
        merged_into_user_id: None,
        security_stamp: "st-1001".to_owned(),
        revoked_before_at: None,
        preferred_locale: Some("zh-CN".to_owned()),
        timezone: Some("UTC".to_owned()),
        erased_at: None,
        lock_version: 0,
        created_at: now,
        created_by_id: None,
        created_by_type: None,
        updated_at: now,
        updated_by_id: None,
        updated_by_type: None,
        deleted_at: None,
        deleted_by_id: None,
        deleted_by_type: None,
    };
    store.insert_user(user.clone()).await.unwrap();
    assert_eq!(store.find_user_by_id(1001).await.unwrap().unwrap(), user);

    let slot = UserIdentity::make_active_slot_key(1001, &IdentityType::Phone);
    let id1 = UserIdentity {
        id: 2001,
        user_id: 1001,
        scope_key: "default".to_owned(),
        identity_type: IdentityType::Phone,
        identifier_key: Some("+971501234567".to_owned()),
        identifier_raw: Some("+971501234567".to_owned()),
        erased_hash: None,
        erased_lock_hash: None,
        is_primary: true,
        verified_at: Some(now),
        verified_source: Some("sms".to_owned()),
        status: IdentityStatus::Active,
        unbound_at: None,
        active_slot_key: Some(slot.clone()),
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
    };
    store.insert_identity(id1.clone()).await.unwrap();
    let mut dup_key = id1.clone();
    dup_key.id = 2002;
    dup_key.active_slot_key = None;
    assert_eq!(
        store.insert_identity(dup_key).await,
        Err(IdentityError::IdentityAlreadyBound)
    );
    let mut dup_slot = id1;
    dup_slot.id = 2003;
    dup_slot.identifier_key = Some("+971509999999".to_owned());
    assert!(matches!(
        store.insert_identity(dup_slot).await,
        Err(IdentityError::Conflict(_))
    ));

    // 6b. 实测密码/TOTP 凭据落库后 DB lookup_hash 恒为 NULL，且非法非空 lookup_hash 被拒绝。
    let mk_cred = |id: i64, ctype: CredentialType, lookup: Option<String>| UserCredential {
        id,
        user_id: 1001,
        credential_type: ctype,
        label: None,
        key_prefix: None,
        secret_hash: (ctype == CredentialType::Password).then(|| "$argon2id$test".to_owned()),
        secret_enc: (ctype == CredentialType::Totp).then(|| "enc:test".to_owned()),
        public_data_json: None,
        status: CredentialStatus::Active,
        is_must_rotate: false,
        active_singleton_key: UserCredential::make_singleton_key(1001, ctype),
        lookup_hash: lookup,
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
    };
    store
        .insert_credential(mk_cred(2501, CredentialType::Password, None))
        .await
        .unwrap();
    store
        .insert_credential(mk_cred(2502, CredentialType::Totp, None))
        .await
        .unwrap();
    assert!(matches!(
        store
            .insert_credential(mk_cred(
                2503,
                CredentialType::Password,
                Some("a".repeat(64))
            ))
            .await,
        Err(IdentityError::Configuration(_))
    ));
    let non_null_lookup: i64 = db
        .query_one_raw(Statement::from_string(
            DbBackend::MySql,
            format!(
                "SELECT COUNT(*) FROM `{}` WHERE credential_type IN ('password','totp','withdrawal_pin','recovery_code') AND lookup_hash IS NOT NULL",
                tables.user_credentials
            ),
        ))
        .await
        .unwrap()
        .unwrap()
        .try_get_by_index(0)
        .unwrap();
    assert_eq!(
        non_null_lookup, 0,
        "secret credentials must have NULL lookup_hash"
    );

    let abs_exp = UtcTimestamp::from_unix_micros(1_760_200_000_000_000);
    let sess = UserSession {
        id: 3001,
        user_id: 1001,
        realm_id: "default".to_owned(),
        session_kind: SessionKind::Web,
        token_hash: "e".repeat(64),
        device_id: Some("tidb-dev".to_owned()),
        device_name: None,
        impersonator_user_id: None,
        tenant_id: Some("t1".to_owned()),
        amr: vec!["pwd".to_owned()],
        active_single_device_key: None,
        last_seen_ip: Some("127.0.0.1".to_owned()),
        last_seen_at: now,
        expires_at: UtcTimestamp::from_unix_micros(1_760_110_000_000_000),
        absolute_expires_at: abs_exp,
        revoked_at: None,
        revoked_reason: None,
        created_at: now,
    };
    store.insert_session(sess).await.unwrap();
    let joined = store
        .find_session_with_user_by_token_hash(&"e".repeat(64))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(joined.user.id, 1001);
    assert!(
        store
            .touch_and_renew_session(
                3001,
                UtcTimestamp::from_unix_micros(1_760_999_000_000_000),
                now,
                None
            )
            .await
            .unwrap()
    );
    assert_eq!(
        store
            .find_session_by_id(3001)
            .await
            .unwrap()
            .unwrap()
            .expires_at,
        abs_exp
    );

    assert!(
        store
            .create_tenant(TenantRecord {
                id: "t1".to_owned(),
                realm_id: "default".to_owned(),
                name: "TiDB Org".to_owned(),
                status: TenantStatus::Active,
                status_reason: None,
                lock_version: 0,
                created_at: now,
                created_by_id: None,
                created_by_type: None,
                updated_at: now,
                updated_by_id: None,
                updated_by_type: None,
                deleted_at: None,
                deleted_by_id: None,
                deleted_by_type: None,
            })
            .await
            .unwrap()
    );
    assert!(
        store
            .add_membership(MembershipRecord {
                id: 4001,
                tenant_id: "t1".to_owned(),
                user_id: 1001,
                role: "owner".to_owned(),
                status: MembershipStatus::Active,
                active_membership_key: Some(MembershipRecord::make_active_key("t1", 1001)),
                created_at: now,
                created_by_id: None,
                created_by_type: None,
                updated_at: now,
                updated_by_id: None,
                updated_by_type: None,
                deleted_at: None,
                deleted_by_id: None,
                deleted_by_type: None,
            })
            .await
            .unwrap()
    );
}

#[tokio::test]
#[ignore = "requires local TiDB at KXED_TEST_TIDB_BASE_URL or mysql://root@127.0.0.1:4100"]
async fn tidb_live_ddl_comments_collation_and_crud_audit() {
    let base = std::env::var("KXED_TEST_TIDB_BASE_URL")
        .unwrap_or_else(|_| "mysql://root@127.0.0.1:4100".to_owned());
    let admin = Database::connect(&base).await.unwrap();
    let suffix = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let db_name = format!("test_kxed_id_sql_r{}_{suffix}", std::process::id());
    admin
        .execute_unprepared(&format!("CREATE DATABASE `{db_name}`"))
        .await
        .unwrap();
    let url = format!("{}/{db_name}", base.trim_end_matches('/'));
    let db = Database::connect(&url).await.unwrap();
    let tables = IdentityTables::with_prefix("kxed").unwrap();
    let db_run = db.clone();
    let outcome = tokio::spawn(async move { run_tidb_audit(&db_run, &tables).await }).await;
    let _ = db.close().await;
    let _ = admin
        .execute_unprepared(&format!("DROP DATABASE IF EXISTS `{db_name}`"))
        .await;
    if let Err(err) = outcome {
        panic!("TiDB audit task failed: {err}");
    }
}
