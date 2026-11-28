use kxed_core::plugin::PluginResult;
use sea_orm::DatabaseConnection;
use std::time::Duration;

/// sqlx 的内存库在最后一条连接关闭时销毁，而池按 idle_timeout 与 max_lifetime 回收连接时不看 min_connections；plugin 在池外持有一条连接，库的生命周期因此与 plugin 一致。
#[cfg(feature = "seaorm-sqlite")]
pub(crate) type Keepalive = sea_orm::sqlx::SqliteConnection;
#[cfg(not(feature = "seaorm-sqlite"))]
pub(crate) type Keepalive = std::convert::Infallible;

/// 与 sqlx 解析规则一致：库名为 `:memory:` 或带 `mode=memory` 参数。
pub(crate) fn is_sqlite_memory(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("sqlite:") else {
        return false;
    };
    let rest = rest.strip_prefix("//").unwrap_or(rest);
    let (database, params) = rest.split_once('?').unwrap_or((rest, ""));
    cfg!(feature = "seaorm-sqlite")
        && (database == ":memory:" || params.split('&').any(|pair| pair == "mode=memory"))
}

/// 用池自己的连接参数打开，连到同一个共享缓存内存库。
#[cfg(feature = "seaorm-sqlite")]
pub(crate) async fn hold(
    connection: &DatabaseConnection,
    budget: Duration,
) -> PluginResult<Keepalive> {
    use sea_orm::sqlx::Connection;
    use sea_orm::{DbErr, RuntimeErr};
    let options = connection.get_sqlite_connection_pool().connect_options();
    match tokio::time::timeout(budget, Keepalive::connect_with(&*options)).await {
        Ok(Ok(keepalive)) => Ok(keepalive),
        Ok(Err(error)) => {
            let error = DbErr::Conn(RuntimeErr::SqlxError(std::sync::Arc::new(error)));
            crate::seaorm::connection::cause::warn("database connection failed", &error);
            Err(crate::seaorm::plugin::database_error(
                "database connection failed",
            ))
        }
        Err(_) => {
            tracing::warn!(reason = "timeout", "database startup timed out");
            Err(crate::seaorm::plugin::database_error(
                "database startup timed out",
            ))
        }
    }
}

#[cfg(not(feature = "seaorm-sqlite"))]
pub(crate) async fn hold(_: &DatabaseConnection, _: Duration) -> PluginResult<Keepalive> {
    Err(crate::seaorm::plugin::database_error(
        "sqlite backend is not compiled",
    ))
}

#[cfg(test)]
mod tests {
    use super::is_sqlite_memory;

    #[test]
    fn memory_urls_follow_the_sqlx_parser() {
        let sqlite = cfg!(feature = "seaorm-sqlite");
        for url in [
            "sqlite::memory:",
            "sqlite://:memory:",
            "sqlite://?mode=memory",
            "sqlite:app?cache=shared&mode=memory",
        ] {
            assert_eq!(is_sqlite_memory(url), sqlite, "{url}");
        }
        for url in [
            "sqlite:app.db?mode=rwc",
            "sqlite://memory.db",
            "postgres://localhost/:memory:",
        ] {
            assert!(!is_sqlite_memory(url), "{url}");
        }
    }
}
