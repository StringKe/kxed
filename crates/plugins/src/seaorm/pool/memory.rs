use crate::seaorm::DatabaseConfig;
use kxed_core::plugin::{PluginResult, ProcessLocalProbe};
use sea_orm::DatabaseConnection;
use std::time::Duration;

#[cfg(feature = "seaorm-sqlite")]
const PROBE_TIMEOUT: Duration = Duration::from_secs(2);

/// `SeaOrmPlugin::from_connection(...)` 在 `declare` 阶段发布的实际连接共享性标记。
#[derive(Clone, Copy, Debug)]
pub(crate) struct SuppliedDatabaseProcessLocal(pub(crate) bool);

/// sqlx 的内存库在最后一条连接关闭时销毁，而池按 idle_timeout 与 max_lifetime 回收连接时不看 min_connections；plugin 在池外持有一条连接，库的生命周期因此与 plugin 一致。
#[cfg(feature = "seaorm-sqlite")]
pub(crate) type Keepalive = sea_orm::sqlx::SqliteConnection;
#[cfg(not(feature = "seaorm-sqlite"))]
#[derive(Debug)]
pub(crate) struct Keepalive;

/// 通过真实 SQLite 连接查询 `pragma_database_list` 判断 `url` 是否打开无文件内存/临时库（只读且不创建磁盘文件）。
pub(crate) fn is_sqlite_memory(url: &str) -> bool {
    #[cfg(feature = "seaorm-sqlite")]
    {
        if !url.starts_with("sqlite:") {
            return false;
        }
        let Ok(options) = url.parse::<sea_orm::sqlx::sqlite::SqliteConnectOptions>() else {
            return false;
        };
        probe_sqlite_options_is_memory(options)
    }
    #[cfg(not(feature = "seaorm-sqlite"))]
    {
        let _ = url;
        false
    }
}

/// 异步查询已建立的 [`DatabaseConnection`] 的真实数据库文件，判断是否为进程内内存 SQLite 数据库。
/// SQLite 文件库、PostgreSQL、MySQL、TiDB 以及未连接占位句柄均返回 `false`。
pub(crate) async fn is_connection_process_local_async(database: &DatabaseConnection) -> bool {
    #[cfg(feature = "seaorm-sqlite")]
    if matches!(
        database.inner,
        sea_orm::DatabaseConnectionType::SqlxSqlitePoolConnection(_)
    ) {
        return match kxed_core::database::database_identity(database).await {
            Ok(identity) => identity.is_none(),
            Err(error) => {
                tracing::debug!(error = %error, "sqlite pragma_database_list probe failed");
                false
            }
        };
    }
    let _ = database;
    false
}

/// 同步判定已建立的 [`DatabaseConnection`] 是否绑定进程内内存 SQLite 数据库（直接查 `pragma_database_list` 的真实 `file`）。
/// SQLite 文件库、PostgreSQL、MySQL、TiDB 以及未连接占位句柄均返回 `false`。
pub fn is_connection_process_local(database: &DatabaseConnection) -> bool {
    #[cfg(feature = "seaorm-sqlite")]
    if matches!(
        database.inner,
        sea_orm::DatabaseConnectionType::SqlxSqlitePoolConnection(_)
    ) {
        if let Ok(handle) = tokio::runtime::Handle::try_current()
            && handle.runtime_flavor() == tokio::runtime::RuntimeFlavor::MultiThread
        {
            return tokio::task::block_in_place(|| {
                handle.block_on(async {
                    tokio::time::timeout(PROBE_TIMEOUT, is_connection_process_local_async(database))
                        .await
                        .unwrap_or(false)
                })
            });
        }
        let pool = database.get_sqlite_connection_pool();
        if let Some(mut conn) = pool.try_acquire() {
            return run_isolated_probe(async move {
                use sea_orm::sqlx::Row as _;
                let row = sea_orm::sqlx::query(
                    "SELECT file FROM pragma_database_list WHERE name = 'main'",
                )
                .fetch_optional(&mut *conn)
                .await
                .ok()
                .flatten();
                drop(conn);
                tokio::task::yield_now().await;
                row.and_then(|row| row.try_get::<Option<String>, _>(0).ok().flatten())
                    .is_none_or(|file| file.is_empty())
            });
        }
        let options = pool.connect_options().as_ref().clone();
        return probe_sqlite_options_is_memory(options);
    }
    let _ = database;
    false
}

#[cfg(feature = "seaorm-sqlite")]
fn probe_sqlite_options_is_memory(options: sea_orm::sqlx::sqlite::SqliteConnectOptions) -> bool {
    let options = options.read_only(true).create_if_missing(false);
    run_isolated_probe(async move {
        use sea_orm::sqlx::{Connection as _, Row as _};
        let Ok(mut conn) = sea_orm::sqlx::SqliteConnection::connect_with(&options).await else {
            return false;
        };
        let row = sea_orm::sqlx::query("SELECT file FROM pragma_database_list WHERE name = 'main'")
            .fetch_optional(&mut conn)
            .await
            .ok()
            .flatten();
        let _ = conn.close().await;
        row.and_then(|row| row.try_get::<Option<String>, _>(0).ok().flatten())
            .is_none_or(|file| file.is_empty())
    })
}

#[cfg(feature = "seaorm-sqlite")]
fn run_isolated_probe<F>(future: F) -> bool
where
    F: std::future::Future<Output = bool> + Send + 'static,
{
    let run = move || -> bool {
        let Ok(rt) = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
        else {
            return false;
        };
        rt.block_on(async move {
            tokio::time::timeout(PROBE_TIMEOUT, future)
                .await
                .unwrap_or(false)
        })
    };
    if tokio::runtime::Handle::try_current().is_ok() {
        std::thread::spawn(run).join().unwrap_or(false)
    } else {
        run()
    }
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
            "sqlite:%3Amemory%3A",
            "sqlite://%3Amemory%3A",
            "sqlite:mem?mode=memory&cache=private",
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
        let dir = tempfile::tempdir().expect("tempdir");
        let absent = dir.path().join("absent.db");
        let absent_url = format!("sqlite://{}?mode=rwc", absent.display());
        assert!(!is_sqlite_memory(&absent_url));
        assert!(
            !absent.exists(),
            "probing an absent sqlite file URL must not create it"
        );
    }

    #[cfg(feature = "seaorm-sqlite")]
    #[tokio::test]
    async fn connection_locality_detects_in_memory_sqlite_variants_and_allows_file_sqlite() {
        use sea_orm::{ConnectOptions, ConnectionTrait, Database, DbBackend, Statement};

        for url in [
            "sqlite::memory:",
            "sqlite::memory:?cache=shared",
            "sqlite://?mode=memory",
            "sqlite:k006_unit?cache=shared&mode=memory",
            "sqlite:file:k006_named?mode=memory&cache=shared",
            "sqlite:%3Amemory%3A",
            "sqlite://%3Amemory%3A",
            "sqlite:mem?mode=memory&cache=private",
        ] {
            let mut opts = ConnectOptions::new(url);
            opts.max_connections(1).min_connections(1);
            let db = Database::connect(opts).await.expect(url);
            let row = db
                .query_one_raw(Statement::from_string(
                    DbBackend::Sqlite,
                    "PRAGMA database_list",
                ))
                .await
                .expect("pragma")
                .expect("main row");
            let file: String = row.try_get("", "file").expect("file");
            assert!(file.is_empty(), "expected empty file for {url}");
            assert!(
                is_connection_process_local(&db),
                "expected in-memory sqlite connection to be process-local: {url}"
            );
            // 连续探测后单连接池仍可正常执行查询（无连接泄露）
            assert!(is_connection_process_local(&db));
            db.query_one_raw(Statement::from_string(DbBackend::Sqlite, "SELECT 1"))
                .await
                .expect("pool usable after probe");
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

    #[cfg(feature = "seaorm-sqlite")]
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn connection_locality_works_on_multi_thread_runtime() {
        use sea_orm::{ConnectOptions, Database};

        for url in ["sqlite:%3Amemory%3A", "sqlite://%3Amemory%3A"] {
            let mut opts = ConnectOptions::new(url);
            opts.max_connections(1).min_connections(1);
            let db = Database::connect(opts).await.expect(url);
            assert!(is_connection_process_local(&db), "{url}");
            db.close().await.expect("close");
        }
    }
}
