//! 账户、成员资格、session、审计记录与订单共用一个 SQLite 文件，多个进程打开同一路径即共享全部状态。
//! 账户表与订单表由本模块的 `Migrator` 建出，认证记录与 session 表由 `FlyAccountPlugin::seaorm` 在 start 时建出。

pub mod accounts;
mod migration;

pub use migration::{account_tables, lock, Migrator};

use kxed::plugins::seaorm::sea_orm::DatabaseConnection;

pub type Db = DatabaseConnection;

/// 单连接内存库：每条新连接都是一个新的空库，用例只能用一条连接。
#[cfg(test)]
pub async fn memory() -> Db {
    use kxed::plugins::seaorm::{migrate_serialized, DatabaseConfig};

    let config = kxed::config::ConfigLoader::testing()
        .with_override("database.url", "sqlite::memory:")
        .and_then(|loader| loader.with_override("database.max_connections", 1))
        .and_then(|loader| loader.load())
        .and_then(|repository| repository.config::<DatabaseConfig>())
        .expect("in-memory database config");
    let db = config.connect().await.expect("in-memory database");
    migrate_serialized::<Migrator>(&db, lock())
        .await
        .expect("migrated in-memory database");
    db
}
