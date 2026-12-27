use crate::seaorm::DatabaseConfig;
use kxed_core::plugin::{PluginResult, ProcessLocalProbe};
use sea_orm::DatabaseConnection;
use std::time::Duration;

/// `SeaOrmPlugin::from_connection(...)` 在 `declare` 阶段发布的实际连接共享性标记。
#[derive(Clone, Copy, Debug)]
pub(crate) struct SuppliedDatabaseProcessLocal(pub(crate) bool);

/// sqlx 的内存库在最后一条连接关闭时销毁，而池按 idle_timeout 与 max_lifetime 回收连接时不看 min_connections；plugin 在池外持有一条连接，库的生命周期因此与 plugin 一致。
#[cfg(feature = "seaorm-sqlite")]
pub(crate) type Keepalive = sea_orm::sqlx::SqliteConnection;
#[cfg(not(feature = "seaorm-sqlite"))]
#[derive(Debug)]
pub(crate) struct Keepalive;

/// 与 sqlx 解析规则一致：库名为空、`:memory:` 或带 `mode=memory` 参数。
pub(crate) fn is_sqlite_memory(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("sqlite:") else {
        return false;
    };
    let rest = rest.strip_prefix("//").unwrap_or(rest);
    let (database, params) = rest.split_once('?').unwrap_or((rest, ""));
    cfg!(feature = "seaorm-sqlite")
        && (database.is_empty()
            || database == ":memory:"
            || params.split('&').any(|pair| pair == "mode=memory"))
}

/// 同步判定已建立的 [`DatabaseConnection`] 是否绑定进程内内存 SQLite 数据库。
/// SQLite 文件库、PostgreSQL、MySQL、TiDB 以及未连接占位句柄均返回 `false`。
pub fn is_connection_process_local(database: &DatabaseConnection) -> bool {
    #[cfg(feature = "seaorm-sqlite")]
    if matches!(
        database.inner,
        sea_orm::DatabaseConnectionType::SqlxSqlitePoolConnection(_)
    ) {
        use sea_orm::sqlx::ConnectOptions as _;
        let options = database.get_sqlite_connection_pool().connect_options();
        if options.get_filename().as_os_str().is_empty() {
            return true;
        }
        // sqlx 对 `:memory:` 生成 `file:sqlx-in-memory-<n>` 占位文件名，直接调 `to_url_lossy()` 会因含冒号触发 URL 解析 panic；
        // 替换为无特殊字符的占位文件名不会改动 `in_memory` 标志，从而安全读取 `mode=memory`。
        let url = options
            .as_ref()
            .clone()
            .filename("kxed_probe.db")
            .to_url_lossy();
        return url
            .query_pairs()
            .any(|(key, value)| key == "mode" && value == "memory");
    }
    let _ = database;
    false
}

/// 统一判定已注册 [`crate::seaorm::SeaOrmPlugin`] 的主库是否进程内（优先看注入连接的实际共享性，否则看 `database.url`）。
pub fn database_is_process_local(probe: &ProcessLocalProbe) -> PluginResult<bool> {
    if let Some(supplied) = probe.published::<SuppliedDatabaseProcessLocal>().last() {
        return Ok(supplied.0);
    }
    Ok(probe.config::<DatabaseConfig>()?.is_process_local())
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
    use super::{is_connection_process_local, is_sqlite_memory};

    #[test]
    fn memory_urls_follow_the_sqlx_parser() {
        let sqlite = cfg!(feature = "seaorm-sqlite");
        for url in [
            "sqlite:",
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

    #[cfg(feature = "seaorm-sqlite")]
    #[tokio::test]
    async fn connection_locality_detects_in_memory_sqlite_variants_and_allows_file_sqlite() {
        use sea_orm::{ConnectOptions, Database};

        for url in [
            "sqlite::memory:",
            "sqlite::memory:?cache=shared",
            "sqlite://?mode=memory",
            "sqlite:k006_unit?cache=shared&mode=memory",
            "sqlite:file:k006_named?mode=memory&cache=shared",
        ] {
            let mut opts = ConnectOptions::new(url);
            opts.max_connections(1).min_connections(1);
            let db = Database::connect(opts).await.expect(url);
            assert!(
                is_connection_process_local(&db),
                "expected in-memory sqlite connection to be process-local: {url}"
            );
            db.close().await.expect("close");
        }

        let dir = tempfile::tempdir().expect("tempdir");
        let file_url = format!(
            "sqlite://{}?mode=rwc",
            dir.path().join("shared.db").display()
        );
        let mut opts = ConnectOptions::new(file_url.clone());
        opts.max_connections(1).min_connections(1);
        let file_db = Database::connect(opts).await.expect("connect file sqlite");
        assert!(
            !is_connection_process_local(&file_db),
            "file-backed sqlite connection must not be treated as process-local: {file_url}"
        );
        file_db.close().await.expect("close");
    }
}
