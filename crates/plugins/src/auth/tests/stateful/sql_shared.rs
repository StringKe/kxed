//! PostgreSQL、MySQL 与 TiDB 上的认证记录共享契约（与 `sql.rs` 共用 `KXED_TEST_AUTH_DATABASE_URL`）：覆盖启动迁移不阻塞写事务、`abilities` 持久化与权限收窄、损坏记录隔离，并提供 `sql_lifecycle` 共用的连接与清理辅助函数。

use crate::auth::{
    AuthError, AuthGuards, AuthPlugin, AuthPrincipal, AuthStore, LoginOptions, SqlAuthStore,
    StatefulAuthConfig, TokenScope, UnavailableCause,
};
use kxed_core::access::{AccessError, Grants, GuardAccess, GuardAccessRegistry};
use kxed_core::testing::EVENT_LIMIT;
use kxed_core::{ExposeSecret, Identity};
use sea_orm::sea_query::{Expr, ExprTrait, Query};
use sea_orm::{ConnectOptions, ConnectionTrait, Database, DatabaseConnection, TransactionTrait};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

pub(super) async fn connect() -> DatabaseConnection {
    let url =
        std::env::var("KXED_TEST_AUTH_DATABASE_URL").expect("set KXED_TEST_AUTH_DATABASE_URL");
    assert!(
        url.starts_with("postgres://")
            || url.starts_with("postgresql://")
            || url.starts_with("mysql://")
    );
    let mut options = ConnectOptions::new(url);
    options
        .max_connections(4)
        .connect_timeout(EVENT_LIMIT)
        .sqlx_logging(false);
    let database = Database::connect(options).await.unwrap();
    SqlAuthStore::migrate(&database, super::TEXT_IDS)
        .await
        .unwrap();
    database
}

/// 同一进程里的用例并发建命名空间；macOS 的系统时钟只到微秒，单靠时间戳会重名。
pub(super) fn namespace(label: &str) -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let next = NEXT.fetch_add(1, Ordering::Relaxed);
    format!("auth_{label}_{}_{nanos}_{next}", std::process::id())
}

pub(super) async fn cleanup(database: &DatabaseConnection, namespace: &str) {
    for table in ["kxed_auth_records", "kxed_auth_subjects"] {
        let query = Query::delete()
            .from_table(table)
            .and_where(Expr::col("namespace").eq(namespace))
            .to_owned();
        database.execute(&query).await.unwrap();
    }
}

/// 结构完整时 migrate 只读目录：写事务持有记录表锁期间启动的进程不排队，也不让后续认证写入排在它的 DDL 后面。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires KXED_TEST_AUTH_DATABASE_URL pointing to an isolated PostgreSQL, MySQL or TiDB test database"]
async fn shared_database_migrate_skips_ddl_while_a_writer_holds_the_table() {
    let database = connect().await;
    let writer = database.begin().await.unwrap();
    writer
        .execute_unprepared("UPDATE kxed_auth_records SET body = body WHERE 1 = 0")
        .await
        .unwrap();
    let migrated = tokio::time::timeout(
        EVENT_LIMIT,
        SqlAuthStore::migrate(&database, super::TEXT_IDS),
    )
    .await;
    assert!(matches!(migrated, Ok(Ok(()))), "{migrated:?}");
    writer.rollback().await.unwrap();
    database.close().await.unwrap();
}

struct ReportAccess;

impl GuardAccess for ReportAccess {
    async fn grants(&self, _: &Identity) -> Result<Grants, AccessError> {
        Ok(Grants::new(["staff"], ["report.view", "report.edit"])?)
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires KXED_TEST_AUTH_DATABASE_URL pointing to an isolated PostgreSQL, MySQL or TiDB test database"]
async fn shared_database_abilities_cap_grants() {
    let database = connect().await;
    let namespace = namespace("abilities");
    let store = SqlAuthStore::new(database.clone(), &namespace)
        .await
        .unwrap();
    let mut running = super::harness()
        .plugin(
            AuthPlugin::new()
                .with_store(store, super::accepting())
                .with_access(ReportAccess),
        )
        .boot()
        .await
        .unwrap();
    let guards = running.require_state::<AuthGuards>().unwrap();
    let registry = running.require_state::<GuardAccessRegistry>().unwrap();
    let sessions = guards.get("user").unwrap().clone();
    let options = LoginOptions {
        abilities: vec!["report.view".to_string()],
        ..LoginOptions::default()
    };
    let issued = sessions
        .issue_token(AuthPrincipal::new("alice"), options)
        .await
        .unwrap();

    let observer = super::sessions(
        Arc::new(
            SqlAuthStore::new(database.clone(), &namespace)
                .await
                .unwrap(),
        ),
        StatefulAuthConfig::default(),
    );
    let stored = observer.session(&issued.session.id).await.unwrap().unwrap();
    assert_eq!(stored.abilities, ["report.view"]);
    let identity = sessions
        .authenticate_token(issued.token.expose_secret())
        .await
        .unwrap();
    assert_eq!(
        guards.token_scope(&identity).await.unwrap(),
        TokenScope::Abilities(vec!["report.view".to_string()])
    );
    let grants = registry.grants(&identity).await.unwrap();
    assert_eq!(grants.roles().count(), 0);
    assert_eq!(grants.permissions().collect::<Vec<_>>(), ["report.view"]);

    running.shutdown().await.unwrap();
    cleanup(&database, &namespace).await;
    database.close().await.unwrap();
}

/// 一条 body 损坏的记录只让读它的认证按 store_corrupt 失败，存储健康探测与其他记录不受影响。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires KXED_TEST_AUTH_DATABASE_URL pointing to an isolated PostgreSQL, MySQL or TiDB test database"]
async fn shared_database_corrupt_record_is_isolated() {
    let database = connect().await;
    let namespace = namespace("corrupt");
    let store = Arc::new(
        SqlAuthStore::new(database.clone(), &namespace)
            .await
            .unwrap(),
    );
    let auth = super::sessions(store.clone(), StatefulAuthConfig::default());
    let broken = auth
        .issue_token(AuthPrincipal::new("alice"), LoginOptions::default())
        .await
        .unwrap();
    let healthy = auth
        .issue_token(AuthPrincipal::new("bob"), LoginOptions::default())
        .await
        .unwrap();
    let query = Query::update()
        .table("kxed_auth_records")
        .value("body", "not a session record")
        .and_where(Expr::col("namespace").eq(namespace.as_str()))
        .and_where(Expr::col("id").eq(broken.session.id.as_str()))
        .to_owned();
    database.execute(&query).await.unwrap();

    let before = UnavailableCause::StoreCorrupt.unavailable_total();
    let read = store
        .load(&broken.session.id, broken.session.last_seen_at, false)
        .await;
    assert!(matches!(read, Err(AuthError::Unavailable)));
    assert!(UnavailableCause::StoreCorrupt.unavailable_total() > before);
    store.health().await.unwrap();
    let identity = auth
        .authenticate_token(healthy.token.expose_secret())
        .await
        .unwrap();
    assert_eq!(identity.subject(), "bob");

    cleanup(&database, &namespace).await;
    database.close().await.unwrap();
}
