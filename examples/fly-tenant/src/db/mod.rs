//! 账户、成员资格、session、审计记录与订单共用一个 SQLite 文件，多个进程打开同一路径即共享全部状态。
//! 账户表与订单表由本模块的 `Migrator` 建出，认证记录与 session 表由 `FlyAccountPlugin::database` 在 start 时建出。

mod migration;

use kxed::plugins::seaorm::sea_orm::{DatabaseConnection, DbErr};
use kxed::plugins::seaorm::{migrate_serialized, DatabaseConfig};

pub type Db = DatabaseConnection;

/// 种子账户要在 plugin 启动前写入，所以先建池再迁移；`DatabaseConfig::connect` 重试多进程同时首次切 WAL 时的 BUSY，
/// 多个进程同时首启时只有取得迁移锁的进程建表。
pub async fn open(config: &DatabaseConfig) -> Result<Db, DbErr> {
    let db = config.connect().await?;
    migrate_serialized::<migration::Migrator>(&db, migration::lock()).await?;
    Ok(db)
}

/// 单连接内存库：每条新连接都是一个新的空库，用例只能用一条连接。
#[cfg(test)]
pub async fn memory() -> Db {
    let config = kxed::config::ConfigLoader::testing()
        .with_override("database.url", "sqlite::memory:")
        .and_then(|loader| loader.with_override("database.max_connections", 1))
        .and_then(|loader| loader.load())
        .and_then(|repository| repository.config::<DatabaseConfig>())
        .expect("in-memory database config");
    open(&config).await.expect("in-memory database")
}
