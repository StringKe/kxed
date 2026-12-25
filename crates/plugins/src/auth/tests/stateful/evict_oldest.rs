use crate::auth::{
    AuthError, AuthKind, AuthPrincipal, AuthSessionInfo, AuthSessions, AuthStore, LoginOptions,
    LoginPolicy, MemoryAuthStore, StatefulAuthConfig, StoredAuthSession,
};
use kxed_core::GuardName;
use kxed_core::audit::ActorIdKind;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

fn make_sessions<S: AuthStore>(store: S) -> AuthSessions {
    AuthSessions::new(
        GuardName::new("user").unwrap(),
        store,
        super::accepting(),
        StatefulAuthConfig::default(),
        ActorIdKind::Varchar(64),
    )
    .unwrap()
}

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64
}

fn synthetic_session(
    id: &str,
    subject: &str,
    created_at: i64,
    created_at_ms: i64,
) -> StoredAuthSession {
    StoredAuthSession {
        info: AuthSessionInfo {
            id: id.to_owned(),
            guard: GuardName::new("user").unwrap(),
            subject: subject.to_owned(),
            tenant: None,
            kind: AuthKind::Token,
            device: format!("dev-{id}"),
            abilities: vec!["*".to_owned()],
            created_at,
            created_at_ms,
            expires_at: created_at + 3_600,
            last_seen_at: created_at,
            idle_secs: 0,
            remember: false,
            impersonator: None,
            ip: None,
            user_agent: None,
            amr: Vec::new(),
        },
        principal: AuthPrincipal::new(subject),
        token_hash: Some(format!("hash-{id}")),
        cookie_id: None,
    }
}

async fn assert_evict_oldest_and_ms_ordering<S: AuthStore + Clone>(store: S) {
    let sessions = make_sessions(store.clone());
    let now = now_secs();
    let audit = super::audit(now);

    // 同一秒内写入 3 条不同毫秒偏移的记录（刻意让 ID 字典序与创建顺序相反以验证确实按毫秒排序）
    let id_oldest = "cccccccccccccccccccccccccccccccc";
    let id_middle = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
    let id_newest = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    for (id, offset_ms) in [(id_oldest, 10), (id_middle, 20), (id_newest, 30)] {
        store
            .issue(
                synthetic_session(id, "alice", now, now * 1_000 + offset_ms),
                LoginPolicy::Concurrent,
                10,
                &audit,
            )
            .await
            .unwrap();
    }

    let listed = sessions.sessions("alice").await.unwrap();
    let listed_ids: Vec<&str> = listed.iter().map(|s| s.id.as_str()).collect();
    assert_eq!(listed_ids, vec![id_newest, id_middle, id_oldest]);

    // 通过公开 issue_token 以 EvictOldest(2) 签发第 4 条：必须原子淘汰最早的两条
    let fourth = sessions
        .issue_token(
            AuthPrincipal::new("alice"),
            LoginOptions {
                device: "dev-4".to_owned(),
                policy: LoginPolicy::evict_oldest_at(2),
                ..LoginOptions::default()
            },
        )
        .await
        .unwrap();
    assert!(fourth.session.created_at_ms >= fourth.session.created_at * 1_000);

    let after = sessions.sessions("alice").await.unwrap();
    assert_eq!(after.len(), 2);
    assert!(after.iter().any(|s| s.id == fourth.session.id));
    assert!(after.iter().any(|s| s.id == id_newest));
    assert!(sessions.session(id_oldest).await.unwrap().is_none());
    assert!(sessions.session(id_middle).await.unwrap().is_none());

    // 非法并发上限 0 必须 fail-closed 返回 AuthError::Invalid
    let bad = sessions
        .issue_token(
            AuthPrincipal::new("alice"),
            LoginOptions {
                policy: LoginPolicy::evict_oldest_at(0),
                ..LoginOptions::default()
            },
        )
        .await;
    assert!(matches!(bad, Err(AuthError::Invalid)));
}

#[tokio::test]
async fn memory_evict_oldest_orders_by_millis_and_bounds_concurrency() {
    let store = Arc::new(MemoryAuthStore::new(1_024).unwrap());
    assert_evict_oldest_and_ms_ordering(Arc::clone(&store)).await;

    let sessions = Arc::new(make_sessions(store));
    let mut handles = Vec::new();
    for i in 0..12 {
        let s = Arc::clone(&sessions);
        handles.push(tokio::spawn(async move {
            s.issue_token(
                AuthPrincipal::new("concurrent-user"),
                LoginOptions {
                    device: format!("c-{i}"),
                    policy: LoginPolicy::evict_oldest_at(3),
                    ..LoginOptions::default()
                },
            )
            .await
            .unwrap();
        }));
    }
    for h in handles {
        h.await.unwrap();
    }
    let final_list = sessions.sessions("concurrent-user").await.unwrap();
    assert_eq!(final_list.len(), 3);
}

#[cfg(feature = "auth-sqlite")]
#[tokio::test]
async fn sqlite_evict_oldest_orders_by_millis_and_bounds_concurrency() {
    use crate::auth::{AuthTables, SqlAuthStore};
    use sea_orm::Database;

    let db = Database::connect("sqlite::memory:").await.unwrap();
    let tables = AuthTables::default();
    SqlAuthStore::migrate_with_tables(&db, ActorIdKind::Varchar(64), &tables)
        .await
        .unwrap();
    let store = SqlAuthStore::new_with_tables(db, "user", tables)
        .await
        .unwrap();
    assert_evict_oldest_and_ms_ordering(store).await;
}

#[cfg(feature = "auth-redis")]
#[tokio::test]
#[ignore = "requires local Redis instance at 127.0.0.1:6379"]
async fn redis_live_evict_oldest_and_ms_ordering() {
    use crate::auth::RedisAuthStore;
    use crate::redis::RedisPlugin;

    let url = std::env::var("KXED_TEST_AUTH_REDIS_URL")
        .or_else(|_| std::env::var("REDIS_URL"))
        .unwrap_or_else(|_| "redis://127.0.0.1:6379".to_owned());
    let prefix = format!(
        "kxed_evict_test_{}",
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    );
    let mut running = super::harness()
        .config_override("redis.url", url)
        .plugin(RedisPlugin::new())
        .boot()
        .await
        .unwrap();
    let pool = running
        .state::<crate::redis::RedisPool>()
        .unwrap()
        .as_ref()
        .clone();
    let store = RedisAuthStore::new(pool, "user")
        .unwrap()
        .with_key_prefix(prefix)
        .unwrap();
    assert_evict_oldest_and_ms_ordering(store).await;
    running.shutdown().await.unwrap();
}

#[cfg(feature = "seaorm-mysql")]
#[tokio::test]
#[ignore = "requires local TiDB/MySQL instance at 127.0.0.1:4000"]
async fn tidb_live_evict_oldest_and_ms_ordering() {
    use crate::auth::{AuthTables, SqlAuthStore};
    use sea_orm::{ConnectionTrait, Database, DbBackend, Statement};

    let base_url = std::env::var("KXED_TEST_TIDB_URL")
        .unwrap_or_else(|_| "mysql://root@127.0.0.1:4000".to_owned())
        .trim_end_matches('/')
        .to_owned();
    let db_name = format!(
        "test_kxed_evict_{}_{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    );
    let admin = Database::connect(&base_url).await.unwrap();
    admin
        .execute_raw(Statement::from_string(
            DbBackend::MySql,
            format!("CREATE DATABASE `{db_name}` CHARACTER SET utf8mb4 COLLATE utf8mb4_bin"),
        ))
        .await
        .unwrap();
    let db_url = format!("{base_url}/{db_name}");
    let run = tokio::spawn(async move {
        let db = Database::connect(&db_url).await.unwrap();
        let tables = AuthTables::default();
        SqlAuthStore::migrate_with_tables(&db, ActorIdKind::Varchar(64), &tables)
            .await
            .unwrap();
        let store = SqlAuthStore::new_with_tables(db, "user", tables)
            .await
            .unwrap();
        assert_evict_oldest_and_ms_ordering(store).await;
    })
    .await;
    let _ = admin
        .execute_raw(Statement::from_string(
            DbBackend::MySql,
            format!("DROP DATABASE IF EXISTS `{db_name}`"),
        ))
        .await;
    run.unwrap();
}
