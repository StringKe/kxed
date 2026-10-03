//! 账户、成员资格、session、审计记录与订单共用一个 SQLite 文件，多个进程打开同一路径即共享全部状态。
//! 账户表与限流计数由 `SeaOrmAccountService` 拥有，这里只管连接、建表顺序与业务表。

use kxed::plugins::auth::sea_orm::sqlx::sqlite::SqliteJournalMode;
use kxed::plugins::auth::sea_orm::{
    ConnectOptions, ConnectionTrait, Database, DatabaseConnection, DbBackend, DbErr, QueryResult,
    RuntimeErr, SqliteTransactionMode, Statement, TransactionOptions, TransactionTrait, Value,
};
use kxed::plugins::livecell::fly::seaorm::SeaOrmAccountService;
use kxed::tokio::time::Instant;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

pub type Db = DatabaseConnection;

/// 账户表由 `SeaOrmAccountService::migrate` 建出，这里只有业务表。
const SCHEMA: &[&str] = &[
    "CREATE TABLE IF NOT EXISTS fly_orders (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        tenant_id TEXT NOT NULL REFERENCES fly_tenants(id),
        reference TEXT NOT NULL,
        title TEXT NOT NULL,
        amount INTEGER NOT NULL,
        created_by INTEGER NOT NULL REFERENCES fly_users(id),
        UNIQUE (tenant_id, reference)
    )",
    "CREATE TABLE IF NOT EXISTS fly_sessions (
        id TEXT PRIMARY KEY,
        bytes BLOB NOT NULL,
        expires_at INTEGER NOT NULL
    )",
    "CREATE INDEX IF NOT EXISTS fly_sessions_expiry ON fly_sessions (expires_at)",
];

/// 多个进程同时写同一文件，WAL 让读者不阻塞写者；sqlx 默认的 busy timeout 负责排队写锁。
/// 建表放进 IMMEDIATE 事务：`IF NOT EXISTS` 先读后写，延迟事务升级写锁时 SQLite 直接返回 BUSY 而不排队。
pub async fn connect(url: &str, max_connections: u32) -> Result<Db, DbErr> {
    let mut options = ConnectOptions::new(url.to_owned());
    options
        .max_connections(max_connections)
        .sqlx_logging(false)
        .map_sqlx_sqlite_opts(|options| options.journal_mode(SqliteJournalMode::Wal));
    let deadline = Instant::now() + CONNECT_TIMEOUT;
    let db = loop {
        match Database::connect(options.clone()).await {
            Ok(db) => break db,
            // 几个进程同时首次切换 WAL 时锁升级直接返回 BUSY，不经过 busy handler。
            Err(error) if busy(&error) && Instant::now() < deadline => {
                kxed::tokio::time::sleep(Duration::from_millis(20)).await;
            }
            Err(error) => return Err(error),
        }
    };
    let immediate = TransactionOptions {
        sqlite_transaction_mode: Some(SqliteTransactionMode::Immediate),
        ..TransactionOptions::default()
    };
    let schema = db.begin_with_options(immediate).await?;
    SeaOrmAccountService::migrate(&schema).await?;
    for statement in SCHEMA {
        schema.execute_unprepared(statement).await?;
    }
    schema.commit().await?;
    Ok(db)
}

fn busy(error: &DbErr) -> bool {
    let DbErr::Conn(RuntimeErr::SqlxError(error)) = error else {
        return false;
    };
    error
        .as_database_error()
        .and_then(|error| error.code())
        .and_then(|code| code.parse::<u32>().ok())
        .is_some_and(|code| matches!(code & 0xff, 5 | 6))
}

pub fn statement(sql: &str, values: Vec<Value>) -> Statement {
    Statement::from_sql_and_values(DbBackend::Sqlite, sql, values)
}

pub async fn execute(
    db: &impl ConnectionTrait,
    sql: &str,
    values: Vec<Value>,
) -> Result<u64, DbErr> {
    Ok(db
        .execute_raw(statement(sql, values))
        .await?
        .rows_affected())
}

pub async fn one(
    db: &impl ConnectionTrait,
    sql: &str,
    values: Vec<Value>,
) -> Result<Option<QueryResult>, DbErr> {
    db.query_one_raw(statement(sql, values)).await
}

pub async fn all(
    db: &impl ConnectionTrait,
    sql: &str,
    values: Vec<Value>,
) -> Result<Vec<QueryResult>, DbErr> {
    db.query_all_raw(statement(sql, values)).await
}

pub fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs() as i64)
}
