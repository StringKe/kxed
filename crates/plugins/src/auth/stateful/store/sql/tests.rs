use super::{AuthTables, SqlAuthStore};
use crate::auth::{
    AuthAudit, AuthKind, AuthPrincipal, AuthSessionInfo, AuthStore, LoginPolicy, RevokeScope,
    StoredAuthSession,
};
use kxed_core::audit::{Actor, ActorIdKind};
use sea_orm::{ConnectOptions, ConnectionTrait, Database, DbBackend, Statement};

fn sample_session(id: &str, subject: &str, now: i64) -> StoredAuthSession {
    StoredAuthSession {
        info: AuthSessionInfo {
            id: id.to_owned(),
            guard: kxed_core::GuardName::new("web").unwrap(),
            subject: subject.to_owned(),
            tenant: None,
            kind: AuthKind::Session,
            device: "browser".to_owned(),
            abilities: Vec::new(),
            created_at: now,
            created_at_ms: 0,
            last_seen_at: now,
            expires_at: now + 3_600,
            idle_secs: 600,
            remember: false,
            impersonator: None,
            ip: None,
            user_agent: None,
            amr: Vec::new(),
        },
        principal: AuthPrincipal::new(subject),
        token_hash: None,
        cookie_id: Some("cookie-a".to_owned()),
    }
}

#[tokio::test]
async fn custom_prefix_tables_support_full_lifecycle_without_default_tables() {
    let mut options = ConnectOptions::new("sqlite::memory:");
    options.max_connections(1).sqlx_logging(false);
    let db = Database::connect(options).await.unwrap();

    let tables = AuthTables::with_prefix("tenant_a").unwrap();
    let kind = ActorIdKind::Varchar(64);
    SqlAuthStore::migrate_with_tables(&db, kind, &tables)
        .await
        .unwrap();
    // 幂等二次迁移必须成功
    SqlAuthStore::migrate_with_tables(&db, kind, &tables)
        .await
        .unwrap();

    let store = SqlAuthStore::new_with_tables(db.clone(), "web", tables.clone())
        .await
        .unwrap();
    store.health().await.unwrap();

    let audit = AuthAudit {
        now: 1_000,
        by: Actor::system().stamp(kind).unwrap(),
        retention_secs: 0,
    };
    store
        .issue(
            sample_session("sess-1", "alice", 1_000),
            LoginPolicy::Concurrent,
            4,
            &audit,
        )
        .await
        .unwrap();

    // idle_secs = 600 -> 节流间隔 60s：5s 内读取跳过续期写库，满 60s 后推进 last_seen_at。
    let throttled = store.load("sess-1", 1_005, true).await.unwrap().unwrap();
    assert_eq!(throttled.info.last_seen_at, 1_000);
    let loaded = store.load("sess-1", 1_060, true).await.unwrap().unwrap();
    assert_eq!(loaded.info.last_seen_at, 1_060);

    assert!(
        store
            .rebind("sess-1", "cookie-a", "cookie-b", 1_006)
            .await
            .unwrap()
    );
    let listed = store.list("alice", 1_007).await.unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].cookie_id.as_deref(), Some("cookie-b"));

    let replaced = store
        .replace("sess-1", sample_session("sess-2", "alice", 1_010), &audit)
        .await
        .unwrap();
    assert!(replaced);

    let revoked = store
        .revoke("alice", RevokeScope::All, &audit)
        .await
        .unwrap();
    assert_eq!(revoked, 1);
    assert!(store.load("sess-2", 1_011, false).await.unwrap().is_none());

    // 确认仅创建了自定义前缀表，默认 kxed_auth_* 表不存在。
    let rows = db
        .query_all_raw(Statement::from_string(
            DbBackend::Sqlite,
            "SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name",
        ))
        .await
        .unwrap();
    let names: Vec<String> = rows
        .into_iter()
        .map(|r| r.try_get("", "name").unwrap())
        .collect();
    assert!(names.contains(&tables.subjects), "{names:?}");
    assert!(names.contains(&tables.records), "{names:?}");
    assert!(
        !names.iter().any(|n| n.starts_with("kxed_auth_")),
        "{names:?}"
    );
}

#[tokio::test]
async fn legacy_records_table_upgrades_idempotently_and_sliding_renewal_never_exceeds_absolute_expiry()
 {
    let mut options = ConnectOptions::new("sqlite::memory:");
    options.max_connections(1).sqlx_logging(false);
    let db = Database::connect(options).await.unwrap();
    let kind = ActorIdKind::Varchar(64);
    let tables = AuthTables::default();

    // 1. 构造真实存量旧表结构（仅 9 个旧业务列 + 9 个审计列，无新列与单设备唯一索引）。
    db.execute_unprepared(
        "CREATE TABLE kxed_auth_subjects (
            namespace VARCHAR(64) NOT NULL, account VARCHAR(64) NOT NULL,
            created_at TEXT NOT NULL DEFAULT (CURRENT_TIMESTAMP),
            created_by_id TEXT NOT NULL DEFAULT '',
            created_by_type VARCHAR(32) NOT NULL DEFAULT '',
            updated_at TEXT NOT NULL DEFAULT (CURRENT_TIMESTAMP),
            updated_by_id TEXT NOT NULL DEFAULT '',
            updated_by_type VARCHAR(32) NOT NULL DEFAULT '',
            deleted_at TEXT NULL,
            deleted_by_id TEXT NULL,
            deleted_by_type VARCHAR(32) NULL,
            PRIMARY KEY (namespace, account)
        )",
    )
    .await
    .unwrap();
    db.execute_unprepared(
        "CREATE TABLE kxed_auth_records (
            namespace VARCHAR(64) NOT NULL, id VARCHAR(32) NOT NULL, account VARCHAR(64) NOT NULL,
            device VARCHAR(128) NOT NULL, expires_at BIGINT NOT NULL, idle_secs BIGINT NOT NULL,
            last_seen_at BIGINT NOT NULL, cookie_id VARCHAR(256) NULL, body TEXT NOT NULL,
            created_at TEXT NOT NULL DEFAULT (CURRENT_TIMESTAMP),
            created_by_id TEXT NOT NULL DEFAULT '',
            created_by_type VARCHAR(32) NOT NULL DEFAULT '',
            updated_at TEXT NOT NULL DEFAULT (CURRENT_TIMESTAMP),
            updated_by_id TEXT NOT NULL DEFAULT '',
            updated_by_type VARCHAR(32) NOT NULL DEFAULT '',
            deleted_at TEXT NULL,
            deleted_by_id TEXT NULL,
            deleted_by_type VARCHAR(32) NULL,
            PRIMARY KEY (namespace, id)
        )",
    )
    .await
    .unwrap();

    // 2. 向旧表写入一条存量活跃会话（绝对到期 1_700_002_000，闲置 600s，上次活跃 1_700_000_000）。
    let base_now = 1_700_000_000_i64;
    let abs_exp = base_now + 2_000;
    let mut legacy_session = sample_session("legacy-1", "alice", base_now);
    legacy_session.info.expires_at = abs_exp;
    legacy_session.info.idle_secs = 600;
    legacy_session.info.amr = vec!["pwd".to_owned(), "otp".to_owned()];
    let body_json = serde_json::to_string(&legacy_session).unwrap();
    let acct_digest = crate::auth::stateful::token::digest("alice");
    let dev_digest = crate::auth::stateful::token::digest("browser");
    db.execute_raw(Statement::from_sql_and_values(
        DbBackend::Sqlite,
        "INSERT INTO kxed_auth_records (namespace, id, account, device, expires_at, idle_secs, \
         last_seen_at, cookie_id, body) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
        [
            "web".into(),
            "legacy-1".into(),
            acct_digest.into(),
            dev_digest.into(),
            (base_now + 600).into(),
            600_i64.into(),
            base_now.into(),
            Some("cookie-legacy".to_owned()).into(),
            body_json.into(),
        ],
    ))
    .await
    .unwrap();

    // 3. 升级旧表两次均必须成功（不再触发 SchemaMismatch），且 6 个增量列与唯一索引全部补齐。
    SqlAuthStore::migrate_with_tables(&db, kind, &tables)
        .await
        .unwrap();
    SqlAuthStore::migrate_with_tables(&db, kind, &tables)
        .await
        .unwrap();

    let store = SqlAuthStore::new_with_tables(db.clone(), "web", tables.clone())
        .await
        .unwrap();

    // 4. 存量旧记录可正常读取并在接近绝对上限时续期，但 expires_at 与 expires_at_utc 严禁越过 absolute_expires_at。
    let near_cap_now = abs_exp - 100;
    // 先在 t = base_now + 500 续期一次推进到 base_now + 1100，再在 t = base_now + 1050 推进，最后在 abs_exp - 100 推进。
    assert!(
        store
            .load("legacy-1", base_now + 500, true)
            .await
            .unwrap()
            .is_some()
    );
    assert!(
        store
            .load("legacy-1", base_now + 1_050, true)
            .await
            .unwrap()
            .is_some()
    );
    assert!(
        store
            .load("legacy-1", base_now + 1_600, true)
            .await
            .unwrap()
            .is_some()
    );
    let renewed = store
        .load("legacy-1", near_cap_now, true)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(renewed.info.last_seen_at, near_cap_now);
    assert_eq!(renewed.info.expires_at, abs_exp);

    let row = db
        .query_one_raw(Statement::from_string(
            DbBackend::Sqlite,
            "SELECT expires_at, expires_at_utc, last_seen_at_utc, absolute_expires_at \
             FROM kxed_auth_records WHERE id = 'legacy-1'",
        ))
        .await
        .unwrap()
        .unwrap();
    let stored_exp: i64 = row.try_get("", "expires_at").unwrap();
    let stored_exp_utc: time::OffsetDateTime = row.try_get("", "expires_at_utc").unwrap();
    let stored_abs_utc: time::OffsetDateTime = row.try_get("", "absolute_expires_at").unwrap();
    assert_eq!(stored_exp, abs_exp);
    assert_eq!(stored_exp_utc.unix_timestamp(), abs_exp);
    assert_eq!(stored_abs_utc.unix_timestamp(), abs_exp);

    // 越过 absolute_expires_at 后必须失效（即使 idle_secs 尚未耗尽）。
    assert!(
        store
            .load("legacy-1", abs_exp, true)
            .await
            .unwrap()
            .is_none()
    );

    // 5. 新写入会话（含 ReplaceAll 单设备互斥）应完整写入全部新列，软删释放 active_single_device_key 后可再登录。
    let audit = AuthAudit {
        now: base_now + 3_000,
        by: Actor::system().stamp(kind).unwrap(),
        retention_secs: 600,
    };
    let mut single_a = sample_session("single-a", "bob", audit.now);
    single_a.info.device = "ios-device-001".to_owned();
    single_a.info.amr = vec!["pwd".to_owned(), "hwk".to_owned()];
    store
        .issue(single_a, LoginPolicy::ReplaceAll, 4, &audit)
        .await
        .unwrap();

    let single_row = db
        .query_one_raw(Statement::from_string(
            DbBackend::Sqlite,
            "SELECT device_id, amr_json, active_single_device_key, absolute_expires_at \
             FROM kxed_auth_records WHERE id = 'single-a'",
        ))
        .await
        .unwrap()
        .unwrap();
    let device_id: Option<String> = single_row.try_get("", "device_id").unwrap();
    let amr_json: Option<String> = single_row.try_get("", "amr_json").unwrap();
    let single_key: Option<String> = single_row.try_get("", "active_single_device_key").unwrap();
    assert_eq!(device_id.as_deref(), Some("ios-device-001"));
    assert_eq!(amr_json.as_deref(), Some("[\"pwd\",\"hwk\"]"));
    assert!(single_key.is_some());

    // 再次 ReplaceAll 登录（含 retention_secs > 0 软删旧行），旧行释放唯一占位键，新行写入无冲突。
    let mut single_b = sample_session("single-b", "bob", audit.now + 10);
    single_b.info.device = "ios-device-002".to_owned();
    let audit_b = AuthAudit {
        now: audit.now + 10,
        ..audit.clone()
    };
    store
        .issue(single_b, LoginPolicy::ReplaceAll, 4, &audit_b)
        .await
        .unwrap();
    assert!(
        store
            .load("single-a", audit_b.now + 1, false)
            .await
            .unwrap()
            .is_none()
    );
    assert!(
        store
            .load("single-b", audit_b.now + 1, false)
            .await
            .unwrap()
            .is_some()
    );
}

#[test]
fn mysql_and_tidb_records_ddl_include_datetime6_ascii_bin_unique_index_and_chinese_comments() {
    let tables = AuthTables::default();
    for dialect in [
        kxed_core::audit::SqlDialect::MySql,
        kxed_core::audit::SqlDialect::TiDb,
    ] {
        let ddl = super::schema::create_statements(dialect, ActorIdKind::BigInt, &tables);
        let records = &ddl[1];
        assert!(
            records.contains("expires_at_utc DATETIME(6) NULL"),
            "{records}"
        );
        assert!(
            records.contains("last_seen_at_utc DATETIME(6) NULL"),
            "{records}"
        );
        assert!(
            records.contains("absolute_expires_at DATETIME(6) NULL"),
            "{records}"
        );
        assert!(
            records.contains("device_id VARCHAR(128) CHARACTER SET ascii COLLATE ascii_bin NULL"),
            "{records}"
        );
        assert!(records.contains("amr_json TEXT NULL"), "{records}");
        assert!(
            records.contains(
                "active_single_device_key VARCHAR(192) CHARACTER SET ascii COLLATE ascii_bin NULL"
            ),
            "{records}"
        );
        assert!(
            records.contains(
                "UNIQUE INDEX uk_kxed_auth_records_single_device (active_single_device_key)"
            ),
            "{records}"
        );
        assert!(
            records.contains("COMMENT '会话绝对过期上限时刻 UTC，滑动续期不可越过'"),
            "{records}"
        );
    }
}
