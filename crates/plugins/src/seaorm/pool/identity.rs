use crate::seaorm::plugin::database_error;
use kxed_core::database::{database_identity, server_identity};
use kxed_core::plugin::{PluginError, PluginResult};
use sea_orm::DatabaseConnection;
use std::time::Duration;
use tokio::time::timeout;

pub(crate) const MISMATCH: &str = "database: the pool given to SeaOrmPlugin::from_connection and database.url are not the same database";

/// 复查池按 `database.url` 新建：交进来的池若连着另一个库，readiness、`require_writable` 与内存库判定都会作用在错误的库上，所以 `by_server` 时比服务器与库（见 `server_identity`）。
/// `new()` 的两个池按同一个 `database.url` 建立，只比库名：比服务器帮不上它，经代理分发到多台 MySQL 时反而会因落在不同节点启动失败。
/// 两个内存 SQLite 都没有身份，无从区分，按一致处理。
pub(crate) async fn require_same_database(
    serving: &DatabaseConnection,
    configured: &DatabaseConnection,
    by_server: bool,
    limit: Duration,
) -> PluginResult {
    let serving = identity_of(serving, by_server, limit).await?;
    let configured = identity_of(configured, by_server, limit).await?;
    if serving == configured {
        Ok(())
    } else {
        Err(PluginError::config(MISMATCH))
    }
}

async fn identity_of(
    connection: &DatabaseConnection,
    by_server: bool,
    limit: Duration,
) -> PluginResult<Option<String>> {
    let identity = async {
        if by_server {
            server_identity(connection).await
        } else {
            database_identity(connection).await
        }
    };
    match timeout(limit, identity).await {
        Ok(Ok(identity)) => Ok(identity),
        Ok(Err(error)) => {
            crate::seaorm::connection::cause::warn("database identity check failed", &error);
            Err(database_error("database identity check failed"))
        }
        Err(_) => {
            tracing::warn!(reason = "timeout", "database identity check timed out");
            Err(database_error("database identity check timed out"))
        }
    }
}
