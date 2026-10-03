//! 账户、成员资格、session、审计记录与订单共用一个 SQLite 文件，多个进程打开同一路径即共享全部状态。

use kxed::plugins::auth::sea_orm::sqlx::sqlite::SqliteJournalMode;
use kxed::plugins::auth::sea_orm::{
    ConnectOptions, ConnectionTrait, Database, DatabaseConnection, DbBackend, DbErr, QueryResult,
    RuntimeErr, SqliteTransactionMode, Statement, TransactionOptions, TransactionTrait, Value,
};
use kxed::tokio::time::Instant;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

pub type Db = DatabaseConnection;

const SCHEMA: &[&str] = &[
    "CREATE TABLE IF NOT EXISTS fly_tenants (id TEXT PRIMARY KEY, name TEXT NOT NULL)",
    "CREATE TABLE IF NOT EXISTS fly_users (
        id INTEGER PRIMARY KEY,
        username TEXT NOT NULL UNIQUE,
        display_name TEXT NOT NULL,
        password_hash TEXT NOT NULL,
        stamp TEXT NOT NULL,
        challenge_failures INTEGER NOT NULL DEFAULT 0,
        challenge_window INTEGER NOT NULL DEFAULT 0,
        totp_secret TEXT,
        totp_pending TEXT,
        totp_pending_expires INTEGER NOT NULL DEFAULT 0,
        totp_last_step INTEGER NOT NULL DEFAULT 0
    )",
    "CREATE TABLE IF NOT EXISTS fly_login_limits (
        bucket TEXT PRIMARY KEY,
        failures INTEGER NOT NULL,
        window_start INTEGER NOT NULL
    )",
    "CREATE INDEX IF NOT EXISTS fly_login_limits_window ON fly_login_limits (window_start)",
    "CREATE TABLE IF NOT EXISTS fly_memberships (
        user_id INTEGER NOT NULL REFERENCES fly_users(id),
        tenant_id TEXT NOT NULL REFERENCES fly_tenants(id),
        role TEXT NOT NULL CHECK (role IN ('admin', 'member')),
        PRIMARY KEY (user_id, tenant_id)
    )",
    "CREATE TABLE IF NOT EXISTS fly_recovery_codes (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        user_id INTEGER NOT NULL REFERENCES fly_users(id),
        salt TEXT NOT NULL,
        code_hash TEXT NOT NULL,
        pending INTEGER NOT NULL
    )",
    "CREATE INDEX IF NOT EXISTS fly_recovery_codes_user ON fly_recovery_codes (user_id, pending)",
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

/// 安全戳、TOTP 密钥与恢复码共用同一随机源，取不到系统随机数时拒绝服务而不是退回弱随机。
pub fn random_bytes<const N: usize>() -> Option<[u8; N]> {
    let mut bytes = [0; N];
    getrandom::fill(&mut bytes).ok()?;
    Some(bytes)
}

pub fn new_stamp() -> Option<String> {
    random_bytes::<16>().map(const_hex::encode)
}
