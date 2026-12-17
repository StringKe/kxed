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

    assert!(store
        .rebind("sess-1", "cookie-a", "cookie-b", 1_006)
        .await
        .unwrap());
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
