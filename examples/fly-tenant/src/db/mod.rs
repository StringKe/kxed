//! 账户、成员资格、session、审计记录与订单共用一个 SQLite 文件，多个进程打开同一路径即共享全部状态。
//! 账户表与限流计数由 `SeaOrmAccountService` 拥有，业务表由本模块的迁移建出。

mod migration;

use kxed::plugins::livecell::fly::seaorm::SeaOrmAccountService;
use kxed::plugins::seaorm::sea_orm::{
    DatabaseConnection, DbErr, SqliteTransactionMode, TransactionOptions, TransactionTrait,
};
use kxed::plugins::seaorm::sea_orm_migration::MigratorTrait;
use kxed::plugins::seaorm::DatabaseConfig;
use std::time::{SystemTime, UNIX_EPOCH};

pub type Db = DatabaseConnection;

/// `DatabaseConfig::connect` 负责多进程同时首次切 WAL 时的 BUSY 重试。建表放进 IMMEDIATE 事务：
/// `IF NOT EXISTS` 与迁移记录都是先读后写，延迟事务升级写锁时 SQLite 直接返回 BUSY 而不排队；
/// 第一个进程持有写锁完成迁移，其余进程排队后看到迁移已经记录。
pub async fn open(config: &DatabaseConfig) -> Result<Db, DbErr> {
    let db = config.connect().await?;
    let immediate = TransactionOptions {
        sqlite_transaction_mode: Some(SqliteTransactionMode::Immediate),
        ..TransactionOptions::default()
    };
    let schema = db.begin_with_options(immediate).await?;
    SeaOrmAccountService::migrate(&schema).await?;
    migration::Migrator::up(&schema, None).await?;
    schema.commit().await?;
    Ok(db)
}

pub fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs() as i64)
}

/// 单连接内存库：每条新连接都是一个新的空库，用例只能用一条连接。
#[cfg(test)]
pub async fn memory() -> Db {
    let config = kxed::ConfigLoader::testing()
        .with_override("database.url", "sqlite::memory:")
        .and_then(|loader| loader.with_override("database.max_connections", 1))
        .and_then(|loader| loader.load())
        .and_then(|repository| repository.section::<DatabaseConfig>())
        .expect("in-memory database config");
    open(&config).await.expect("in-memory database")
}
