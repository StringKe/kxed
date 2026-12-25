//! 经插件自己的 `connect_options` 建池，在 `KXED_TEST_SEAORM_DATABASE_URL` 指向的隔离测试库上验证归还检查与探测。
//! 代理只扣住服务端回包，不丢字节，因此被取消的 `BEGIN` 一定已送达服务端。
#![cfg(any(feature = "seaorm-postgres", feature = "seaorm-mysql"))]

mod app_err;
#[cfg(feature = "seaorm-mysql")]
mod desync;
mod fence;
mod identity;
mod lock_version;
#[cfg(feature = "seaorm-migration")]
mod migration;
#[cfg(feature = "seaorm-migration")]
mod migration_process;
#[cfg(feature = "seaorm-migration")]
mod migration_release;
#[cfg(feature = "seaorm-migration")]
mod migration_steps;
mod proxy;
mod replay;
#[cfg(feature = "seaorm-mysql")]
mod start_cancel;
#[cfg(feature = "seaorm-mysql")]
mod tidb_session_preset;
mod timeout;
#[cfg(feature = "seaorm-mysql")]
mod tx_cancel;
#[cfg(feature = "seaorm-mysql")]
mod tx_cancel_local_wait;
#[cfg(feature = "seaorm-mysql")]
mod tx_cancel_multikey;
#[cfg(feature = "seaorm-mysql")]
mod tx_cancel_register;
#[cfg(feature = "seaorm-mysql")]
mod tx_cancel_rollback;
#[cfg(feature = "seaorm-mysql")]
mod tx_cancel_stmt;

use crate::seaorm::DatabaseConfig;
use crate::seaorm::pool::health::{PoolState, probe};
use crate::seaorm::tests::metrics_support::Counters;
use kxed_core::ConfigLoader;
use proxy::Proxy;
use sea_orm::{
    ConnectionTrait, Database, DatabaseConnection, DbBackend, Statement, TransactionTrait,
};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const URL: &str = "KXED_TEST_SEAORM_DATABASE_URL";

/// 同一进程里的用例并发建表；macOS 的系统时钟只到微秒，单靠时间戳会重名。
static NEXT_TABLE: AtomicU32 = AtomicU32::new(0);

fn unique_table(prefix: &str) -> String {
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    let sequence = NEXT_TABLE.fetch_add(1, Ordering::Relaxed);
    format!(
        "{prefix}_{}_{}_{sequence}",
        std::process::id(),
        stamp.as_micros()
    )
}

fn server() -> String {
    std::env::var(URL).expect("set KXED_TEST_SEAORM_DATABASE_URL")
}

fn server_with(scheme: &str) -> String {
    let url = server();
    assert!(url.starts_with(scheme), "{URL} must use a {scheme} URL");
    url
}

/// 单连接池，归还期限远长于冻结时长：归还检查不会因超时硬关闭连接而掩盖残留事务。
fn config(url: &str, writable: bool) -> Arc<DatabaseConfig> {
    ConfigLoader::testing()
        .with_override("database.url", url)
        .unwrap()
        .with_override("database.max_connections", 1)
        .unwrap()
        .with_override("database.min_connections", 1)
        .unwrap()
        .with_override("database.release_ping_timeout", "10s")
        .unwrap()
        .with_override("database.require_writable", writable)
        .unwrap()
        .load()
        .unwrap()
        .config::<DatabaseConfig>()
        .unwrap()
}

async fn scalar(db: &DatabaseConnection, sql: impl Into<String>) -> i64 {
    let statement = Statement::from_string(db.get_database_backend(), sql);
    let row = db.query_one_raw(statement).await.unwrap().unwrap();
    row.try_get_by_index::<i64>(0).unwrap()
}

async fn session(db: &DatabaseConnection) -> i64 {
    let sql = match db.get_database_backend() {
        DbBackend::Postgres => "SELECT CAST(pg_backend_pid() AS BIGINT)",
        _ => "SELECT CAST(CONNECTION_ID() AS SIGNED)",
    };
    scalar(db, sql).await
}

/// 归还在后台任务里完成：连接回到池里之后才能冻结，否则 `begin` 卡在取连接上，BEGIN 根本没有发出。
async fn idle(db: &DatabaseConnection) {
    let idle = || match db.get_database_backend() {
        #[cfg(feature = "seaorm-postgres")]
        DbBackend::Postgres => db.get_postgres_connection_pool().num_idle(),
        #[cfg(feature = "seaorm-mysql")]
        DbBackend::MySql => db.get_mysql_connection_pool().num_idle(),
        backend => panic!("unsupported backend {backend:?}"),
    };
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        while idle() != 1 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the pooled connection never returned to the pool within EVENT_LIMIT");
}

struct Cancelled {
    before: i64,
    after: i64,
    visible: i64,
}

/// BEGIN 已送达而回复被扣住时取消 `db.begin()`，解冻后在同一池做 autocommit INSERT，从独立连接数行。
async fn cancel_begin_then_insert(url: &str) -> Cancelled {
    let table = unique_table("kxed_release");
    let direct = Database::connect(url).await.unwrap();
    let create = format!("CREATE TABLE {table} (id INTEGER NOT NULL)");
    direct.execute_unprepared(&create).await.unwrap();
    let proxy = Proxy::start(url).await;
    let pool = Database::connect(config(&proxy.url, false).connect_options())
        .await
        .unwrap();
    let before = session(&pool).await;
    idle(&pool).await;
    proxy.freeze();
    let begin = tokio::time::timeout(Duration::from_millis(300), pool.begin()).await;
    assert!(
        begin.is_err(),
        "BEGIN must still wait for its withheld reply"
    );
    tokio::time::sleep(Duration::from_millis(700)).await;
    proxy.thaw();
    let insert = format!("INSERT INTO {table} (id) VALUES (1)");
    pool.execute_unprepared(&insert).await.unwrap();
    let after = session(&pool).await;
    let visible = scalar(&direct, format!("SELECT COUNT(*) FROM {table}")).await;
    pool.close().await.unwrap();
    let remove = format!("DROP TABLE {table}");
    direct.execute_unprepared(&remove).await.unwrap();
    Cancelled {
        before,
        after,
        visible,
    }
}

/// PostgreSQL 上残留事务的连接被关闭，INSERT 落在新连接上并提交。
#[cfg(feature = "seaorm-postgres")]
#[tokio::test]
#[ignore = "requires KXED_TEST_SEAORM_DATABASE_URL pointing to an isolated PostgreSQL test database"]
async fn a_cancelled_begin_does_not_leak_its_transaction_on_postgres() {
    let url = server_with("postgres");
    let counters = Counters::default();
    let _guard = metrics::set_default_local_recorder(&counters);
    let outcome = cancel_begin_then_insert(&url).await;
    assert_eq!(
        outcome.visible, 1,
        "the autocommit INSERT landed in a leaked transaction"
    );
    assert_ne!(outcome.before, outcome.after);
    let closed = "kxed_database_release_close_total{reason=transaction}";
    assert_eq!(counters.value(closed), 1);
}

/// MySQL 与 TiDB 上归还检查的 ROLLBACK 结束残留事务，连接本身留在池里。
#[cfg(feature = "seaorm-mysql")]
#[tokio::test]
#[ignore = "requires KXED_TEST_SEAORM_DATABASE_URL pointing to an isolated MySQL or TiDB test database"]
async fn a_cancelled_begin_does_not_leak_its_transaction_on_mysql() {
    let url = server_with("mysql");
    let counters = Counters::default();
    let _guard = metrics::set_default_local_recorder(&counters);
    let outcome = cancel_begin_then_insert(&url).await;
    assert_eq!(
        outcome.visible, 1,
        "the autocommit INSERT landed in a leaked transaction"
    );
    assert_eq!(
        outcome.before, outcome.after,
        "the rolled back connection stays pooled"
    );
    for reason in ["timeout", "error"] {
        let name = format!("kxed_database_release_close_total{{reason={reason}}}");
        assert_eq!(counters.value(&name), 0, "{reason}");
    }
}

/// 空闲期被断开的池内连接让业务池 ping 报 IO 错误；复查池应答时这次探测成功，死连接随后被替换。
#[tokio::test]
#[ignore = "requires KXED_TEST_SEAORM_DATABASE_URL pointing to an isolated PostgreSQL, MySQL or TiDB test database"]
async fn a_severed_pool_connection_is_rechecked_by_the_probe_pool() {
    let proxy = Proxy::start(&server()).await;
    let config = config(&proxy.url, false);
    let pool = Database::connect(config.connect_options()).await.unwrap();
    let fallback = Database::connect(config.probe_connect_options())
        .await
        .unwrap();
    pool.ping().await.unwrap();
    proxy.sever();
    tokio::time::sleep(Duration::from_millis(200)).await;
    let state = probe(&pool, &fallback, Duration::from_secs(5), false).await;
    assert!(
        matches!(state, Ok(PoolState::Served)),
        "a connection dropped while idle must not fail the probe while the database answers"
    );
    pool.ping().await.expect("the dead connection is replaced");
}

/// 可写主库上探测与归还检查都通过，归还的连接被复用而不是关闭。
#[tokio::test]
#[ignore = "requires KXED_TEST_SEAORM_DATABASE_URL pointing to an isolated PostgreSQL, MySQL or TiDB primary"]
async fn writable_checks_pass_on_a_primary() {
    let config = config(&server(), true);
    let pool = Database::connect(config.connect_options()).await.unwrap();
    let fallback = Database::connect(config.probe_connect_options())
        .await
        .unwrap();
    let state = probe(&pool, &fallback, Duration::from_secs(5), true).await;
    assert!(
        matches!(state, Ok(PoolState::Served)),
        "a primary must pass the writable probe"
    );
    let first = session(&pool).await;
    assert_eq!(
        session(&pool).await,
        first,
        "a clean release keeps the connection"
    );
}
