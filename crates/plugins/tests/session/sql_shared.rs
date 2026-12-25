#![cfg(all(
    feature = "session",
    any(feature = "seaorm-postgres", feature = "seaorm-mysql")
))]

use axum::Router;
use axum::body::Body;
use axum::http::Request;
use axum::http::header::{COOKIE, SET_COOKIE};
use axum::routing::get;
use http_body_util::BodyExt;
use kxed_core::ProcessTopology;
use kxed_core::testing::{
    EVENT_LIMIT, PluginHarness, RunningPluginHarness, STORAGE_SETTLE, UNTESTED_LEASE,
};
use kxed_plugins::seaorm::SeaOrmPlugin;
use kxed_plugins::session::tower_sessions::session::Id;
use kxed_plugins::session::{
    LoadedRecord, Session, SessionBackend, SessionClass, SessionKey, SessionPlugin,
    SessionStoreLocality, SessionStoreScope, SqlSessionStore, StoredRecord,
};
use sea_orm::sea_query::{Expr, ExprTrait, Query};
use sea_orm::{
    ConnectionTrait, Database, DatabaseConnection, DbBackend, Statement, TransactionTrait,
};
use time::{Duration, OffsetDateTime};
use tokio::sync::RwLock;
use tower::ServiceExt;

/// 删索引的用例独占，其余用例共享：缺索引期间别的用例启动时的 migrate 会走 DDL，撞上那里持锁的写事务。
static SCHEMA: RwLock<()> = RwLock::const_new(());

fn record(bytes: &[u8], expiry: OffsetDateTime) -> StoredRecord {
    StoredRecord {
        bytes: bytes.to_vec(),
        expiry,
        class: SessionClass::Authenticated,
    }
}

fn fresh() -> SessionKey {
    SessionKey::of(&Id::default())
}

async fn exists(database: &DatabaseConnection, id: impl ToString) -> bool {
    exists_in(database, "kxed_session_records", id).await
}

async fn exists_in(database: &DatabaseConnection, table: &str, id: impl ToString) -> bool {
    let query = Query::select()
        .column("id")
        .from(table.to_owned())
        .and_where(Expr::col("id").eq(id.to_string()))
        .to_owned();
    database.query_one(&query).await.unwrap().is_some()
}

/// 两个连接池指向同一个 PostgreSQL、MySQL 或 TiDB 测试库，验证与 SQLite 相同的 store 合同；只写本用例新建的 id。
#[tokio::test]
#[ignore = "requires KXED_TEST_SESSION_DATABASE_URL pointing to an isolated PostgreSQL, MySQL or TiDB test database"]
async fn shared_database_session_contract() {
    let url = std::env::var("KXED_TEST_SESSION_DATABASE_URL")
        .expect("set KXED_TEST_SESSION_DATABASE_URL to an isolated test database");
    let _schema = SCHEMA.read().await;
    let first = Database::connect(&url).await.unwrap();
    let second = Database::connect(&url).await.unwrap();
    let (migrate_first, migrate_second) = tokio::join!(
        SqlSessionStore::migrate(&first),
        SqlSessionStore::migrate(&second)
    );
    migrate_first.unwrap();
    migrate_second.unwrap();
    let one = SqlSessionStore::new(first.clone()).await.unwrap();
    let two = SqlSessionStore::new(second.clone()).await.unwrap();
    assert!(!one.is_process_local());
    let later = OffsetDateTime::now_utc() + Duration::hours(1);

    let id = fresh();
    assert!(one.create(id, &record(b"shared", later)).await.unwrap());
    assert!(!two.create(id, &record(b"other", later)).await.unwrap());
    assert_eq!(
        two.load(id, 1024).await.unwrap(),
        LoadedRecord::Encoded(b"shared".to_vec())
    );
    two.save(id, &record(&[9; 600], later)).await.unwrap();
    assert_eq!(one.load(id, 599).await.unwrap(), LoadedRecord::Oversized);
    assert_eq!(
        one.load(id, 600).await.unwrap(),
        LoadedRecord::Encoded(vec![9; 600])
    );
    one.delete(id).await.unwrap();
    two.save(id, &record(b"late", later)).await.unwrap();
    assert_eq!(one.load(id, 1024).await.unwrap(), LoadedRecord::Missing);
    assert!(!exists(&first, id).await);

    let writer = SqlSessionStore::new(second.clone())
        .await
        .unwrap()
        .with_table_prefix(format!("sweep_{:x}", Id::default().0))
        .unwrap();
    writer.migrate_tables().await.unwrap();
    let reader = one.with_tables(writer.tables().clone()).unwrap();
    let alternate = writer.clone().with_namespace("other");
    let observer = reader.clone().with_namespace("other");
    let past = OffsetDateTime::now_utc() - Duration::minutes(1);
    for trigger in [1, 7, 31] {
        let expired = fresh();
        let live = fresh();
        for attempt in 1..=32 {
            if attempt == trigger {
                assert!(reader.create(expired, &record(b"old", past)).await.unwrap());
                assert_eq!(
                    writer.load(expired, 1024).await.unwrap(),
                    LoadedRecord::Missing
                );
            }
            let key = if attempt == 1 { live } else { fresh() };
            let store = if attempt % 2 == 0 {
                &writer
            } else {
                &alternate
            };
            assert!(store.create(key, &record(b"new", later)).await.unwrap());
            if attempt >= trigger {
                assert_eq!(
                    exists_in(&first, &writer.tables().records, expired).await,
                    attempt < 32
                );
            }
        }
        assert_eq!(
            observer.load(live, 1024).await.unwrap(),
            LoadedRecord::Encoded(b"new".to_vec())
        );
        assert_eq!(
            reader.load(live, 1024).await.unwrap(),
            LoadedRecord::Missing
        );
    }
    for table in [&writer.tables().leases, &writer.tables().records] {
        first
            .execute_unprepared(&format!("DROP TABLE {table}"))
            .await
            .unwrap();
    }
    first.close().await.unwrap();
    second.close().await.unwrap();
}

async fn until_async(what: &str, mut ready: impl AsyncFnMut() -> bool) {
    tokio::time::timeout(STORAGE_SETTLE, async {
        while !ready().await {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("{what} did not settle within STORAGE_SETTLE"));
}

/// 两个连接池上的 `session_block` 租约：同一 key 只有一个持有者，只有持有者能释放，1ms 租约到期后另一边接手。
#[tokio::test]
#[ignore = "requires KXED_TEST_SESSION_DATABASE_URL pointing to an isolated PostgreSQL, MySQL or TiDB test database"]
async fn shared_database_session_block_leases() {
    let url = std::env::var("KXED_TEST_SESSION_DATABASE_URL")
        .expect("set KXED_TEST_SESSION_DATABASE_URL to an isolated test database");
    let _schema = SCHEMA.read().await;
    let first = Database::connect(&url).await.unwrap();
    let second = Database::connect(&url).await.unwrap();
    SqlSessionStore::migrate(&first).await.unwrap();
    let one = SqlSessionStore::new(first.clone()).await.unwrap();
    let two = SqlSessionStore::new(second.clone()).await.unwrap();
    assert!(one.supports_lease());

    let key = fresh();
    assert!(one.try_lease(key, 1, UNTESTED_LEASE).await.unwrap());
    assert!(!two.try_lease(key, 2, UNTESTED_LEASE).await.unwrap());
    two.release_lease(key, 2).await.unwrap();
    assert!(!two.try_lease(key, 2, UNTESTED_LEASE).await.unwrap());
    one.release_lease(key, 1).await.unwrap();
    assert!(two.try_lease(key, 2, UNTESTED_LEASE).await.unwrap());
    two.release_lease(key, 2).await.unwrap();

    let expiring = fresh();
    let held = fresh();
    let short = std::time::Duration::from_millis(1);
    assert!(one.try_lease(expiring, 1, short).await.unwrap());
    assert!(one.try_lease(held, 1, UNTESTED_LEASE).await.unwrap());
    until_async("an expired lease", async || {
        two.try_lease(expiring, 2, UNTESTED_LEASE).await.unwrap()
    })
    .await;
    assert!(!two.try_lease(held, 2, UNTESTED_LEASE).await.unwrap());
    two.release_lease(expiring, 2).await.unwrap();
    one.release_lease(held, 1).await.unwrap();
    first.close().await.unwrap();
    second.close().await.unwrap();
}

/// 结构完整时 migrate 只读目录：写事务持有表锁期间启动的进程不排队，也不让后续写入排在它的 DDL 后面。
/// PostgreSQL 上缺索引时 DDL 在 `lock_timeout` 后失败而不是排队，锁释放后再次迁移补齐。
#[tokio::test]
#[ignore = "requires KXED_TEST_SESSION_DATABASE_URL pointing to an isolated PostgreSQL, MySQL or TiDB test database"]
async fn migrate_skips_ddl_while_a_writer_holds_the_table() {
    let url = std::env::var("KXED_TEST_SESSION_DATABASE_URL")
        .expect("set KXED_TEST_SESSION_DATABASE_URL to an isolated test database");
    let _schema = SCHEMA.write().await;
    let database = Database::connect(&url).await.unwrap();
    SqlSessionStore::migrate(&database).await.unwrap();
    let writer = database.begin().await.unwrap();
    writer
        .execute_unprepared("UPDATE kxed_session_records SET expires_at = expires_at WHERE 1 = 0")
        .await
        .unwrap();
    let migrated = tokio::time::timeout(EVENT_LIMIT, SqlSessionStore::migrate(&database)).await;
    assert!(matches!(migrated, Ok(Ok(()))), "{migrated:?}");
    writer.rollback().await.unwrap();
    blocked_migration_fails_closed(&database).await;
    database.close().await.unwrap();
}

async fn blocked_migration_fails_closed(database: &DatabaseConnection) {
    if database.get_database_backend() != DbBackend::Postgres {
        return;
    }
    database
        .execute_unprepared("DROP INDEX kxed_session_record_expiry")
        .await
        .unwrap();
    let writer = database.begin().await.unwrap();
    writer
        .execute_unprepared("UPDATE kxed_session_records SET expires_at = expires_at WHERE 1 = 0")
        .await
        .unwrap();
    let migrated = tokio::time::timeout(EVENT_LIMIT, SqlSessionStore::migrate(database))
        .await
        .expect("the migration must not wait for writers indefinitely");
    assert!(migrated.is_err(), "{migrated:?}");
    writer.rollback().await.unwrap();
    SqlSessionStore::migrate(database).await.unwrap();
    let restored = database
        .query_one_raw(Statement::from_string(
            DbBackend::Postgres,
            "SELECT to_regclass('kxed_session_record_expiry') IS NOT NULL",
        ))
        .await
        .unwrap()
        .unwrap();
    assert!(restored.try_get_by_index::<bool>(0).unwrap());
}

async fn counter(session: Session) -> String {
    let value = session.get::<u64>("counter").await.unwrap().unwrap_or(0);
    session.insert("counter", value + 1).await.unwrap();
    value.to_string()
}

async fn configured_node(url: &str) -> RunningPluginHarness {
    PluginHarness::new()
        .topology(ProcessTopology::cluster())
        .config_override("session.backend", "database")
        .config_override("database.url", url)
        .plugin(SeaOrmPlugin::new())
        .plugin(SessionPlugin::new())
        .boot_http(Router::new().route("/", get(counter)), None)
        .await
        .unwrap()
}

async fn visit(node: &RunningPluginHarness, cookie: Option<&str>) -> (String, Option<String>) {
    let mut request = Request::builder().uri("/");
    if let Some(cookie) = cookie {
        request = request.header(COOKIE, cookie);
    }
    let response = node
        .http()
        .unwrap()
        .oneshot(request.body(Body::empty()).unwrap())
        .await
        .unwrap();
    let cookie = response.headers().get(SET_COOKIE).map(|value| {
        value
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_owned()
    });
    let body = response.into_body().collect().await.unwrap().to_bytes();
    (String::from_utf8(body.to_vec()).unwrap(), cookie)
}

/// 多实例通过 `SessionPlugin::new()` 与 `session.backend = "database"` 共享同一数据库时，会话跨进程可读且表内仅存储摘要键。
#[tokio::test]
#[ignore = "requires KXED_TEST_SESSION_DATABASE_URL pointing to an isolated PostgreSQL, MySQL or TiDB test database"]
async fn the_configured_database_backend_shares_sessions_across_cluster_processes() {
    let url = std::env::var("KXED_TEST_SESSION_DATABASE_URL")
        .expect("set KXED_TEST_SESSION_DATABASE_URL to an isolated test database");
    let _schema = SCHEMA.read().await;
    let mut one = configured_node(&url).await;
    let mut two = configured_node(&url).await;
    for node in [&one, &two] {
        let scope = node.require_state::<SessionStoreScope>().unwrap();
        assert_eq!(scope.locality(), SessionStoreLocality::Shared);
        assert!(!scope.is_degraded());
    }
    let (first, cookie) = visit(&one, None).await;
    assert_eq!(first, "0");
    let cookie = cookie.expect("the first visit issues a session cookie");
    let (second, _) = visit(&two, Some(&cookie)).await;
    assert_eq!(second, "1");
    let id: Id = cookie.split_once('=').unwrap().1.parse().unwrap();
    let database = Database::connect(&url).await.unwrap();
    assert!(!exists(&database, id).await);
    assert!(exists(&database, SessionKey::of(&id)).await);
    database.close().await.unwrap();
    one.shutdown().await.unwrap();
    two.shutdown().await.unwrap();
}
