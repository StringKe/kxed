//! 账户、成员资格、session、审计记录与订单共用一个 SQLite 文件，多个进程打开同一路径即共享全部状态。
//! 账户表与限流计数由 `SeaOrmAccountService` 拥有，session 表由 `SqlSessionStore::migrate` 建出，订单表由本模块的迁移建出。

mod migration;

use kxed::plugins::livecell::fly::seaorm::SeaOrmAccountService;
use kxed::plugins::seaorm::sea_orm::{DatabaseConnection, DbErr};
use kxed::plugins::seaorm::{DatabaseConfig, MigrationLock, SerializedMigration};

pub type Db = DatabaseConnection;

/// `DatabaseConfig::connect` 负责多进程同时首次切 WAL 时的 BUSY 重试；账户表与订单表在同一个迁移事务里，
/// 多个进程同时首启时只有取得迁移锁的进程建表。
pub async fn open(config: &DatabaseConfig) -> Result<Db, DbErr> {
    let db = config.connect().await?;
    let schema =
        SerializedMigration::begin(&db, MigrationLock::new("fly_tenant.migrations")).await?;
    if let Err(error) = SeaOrmAccountService::migrate(schema.transaction()).await {
        schema.abort().await?;
        return Err(error);
    }
    schema.up::<migration::Migrator>().await?;
    Ok(db)
}

/// 单连接内存库：每条新连接都是一个新的空库，用例只能用一条连接。
#[cfg(test)]
pub async fn memory() -> Db {
    let config = kxed::config::ConfigLoader::testing()
        .with_override("database.url", "sqlite::memory:")
        .and_then(|loader| loader.with_override("database.max_connections", 1))
        .and_then(|loader| loader.load())
        .and_then(|repository| repository.section::<DatabaseConfig>())
        .expect("in-memory database config");
    open(&config).await.expect("in-memory database")
}
