use crate::plugin::database_error;
use kxed_core::database::server_identity;
use kxed_core::plugin::{PluginError, PluginResult};
use sea_orm::DatabaseConnection;
use std::time::Duration;
use tokio::time::timeout;

pub(crate) const MISMATCH: &str = "database: the pool given to SeaOrmPlugin::from_connection and database.url are not the same database";

/// 复查池按 `database.url` 新建：业务池若连着另一个库，readiness、`require_writable` 与内存库判定都会作用在错误的库上。
/// 比的是服务器与库（见 `server_identity`），另一台服务器上的同名库同样不一致；两个内存 SQLite 都没有身份，无从区分，按一致处理。
pub(crate) async fn require_same_database(
    serving: &DatabaseConnection,
    configured: &DatabaseConnection,
    limit: Duration,
) -> PluginResult {
    let serving = identity_of(serving, limit).await?;
    let configured = identity_of(configured, limit).await?;
    if serving == configured {
        Ok(())
    } else {
        Err(PluginError::config(MISMATCH))
    }
}

async fn identity_of(
    connection: &DatabaseConnection,
    limit: Duration,
) -> PluginResult<Option<String>> {
    match timeout(limit, server_identity(connection)).await {
        Ok(Ok(identity)) => Ok(identity),
        Ok(Err(error)) => {
            crate::cause::warn("database identity check failed", &error);
            Err(database_error("database identity check failed"))
        }
        Err(_) => {
            tracing::warn!(kind = "timeout", "database identity check timed out");
            Err(database_error("database identity check timed out"))
        }
    }
}
