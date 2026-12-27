use crate::seaorm::DatabaseConfig;
use kxed_core::plugin::{PluginResult, ProcessLocalProbe};
use sea_orm::DatabaseConnection;
use std::time::Duration;

#[cfg(feature = "seaorm-sqlite")]
const PROBE_TIMEOUT: Duration = Duration::from_secs(2);

/// SQLite 连接或配置是否为进程内内存库的探测结论。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConnectionLocality {
    /// 确认非进程内内存库（如 SQLite 文件库、PostgreSQL、MySQL、TiDB 或未连接占位句柄）。
    Shared,
    /// 确认绑定进程内内存/临时 SQLite 数据库。
    ProcessLocal,
    /// 无法确认数据库是否为进程本地内存库（如连接池唯一连接被占用导致 `pragma_database_list` 探测超时或失败）。
    Indeterminate(String),
}

impl ConnectionLocality {
    pub fn is_process_local(&self) -> bool {
        matches!(self, Self::ProcessLocal)
    }

    /// 多进程拓扑下是否需要拦截或显式 `fabric.allow_process_local` 放行（fail-closed）。
    pub fn blocks_multi_process(&self) -> bool {
        !matches!(self, Self::Shared)
    }

    /// 探测超时或失败时返回 `Indeterminate`（不放行）。
    pub fn into_check_result(self) -> Result<bool, String> {
        match self {
            Self::Shared => Ok(false),
            Self::ProcessLocal => Ok(true),
            Self::Indeterminate(reason) => Err(reason),
        }
    }
}

/// 无法确认 SQLite 数据库是否为进程本地内存库时的统一 fail-closed 错误说明。
pub fn format_indeterminate_reason(component: &str, surface: &str, reason: &str) -> String {
    format!(
        "{component} is unable to verify whether its SQLite database is a process-local in-memory database ({reason}); switch to a shared database, ensure an idle connection is available for preflight probing, or set fabric.allow_process_local = [\"{surface}\"]"
    )
}

#[derive(Clone, Debug)]
pub(crate) struct SuppliedDatabaseProcessLocal(pub(crate) ConnectionLocality);

#[cfg(feature = "seaorm-sqlite")]
pub(crate) type Keepalive = sea_orm::sqlx::SqliteConnection;
#[cfg(not(feature = "seaorm-sqlite"))]
#[derive(Debug)]
pub(crate) struct Keepalive;

/// 第一步：仅凭 sqlx 解析出的连接选项判断是否为内存库，无需获取连接或发起查询。
#[cfg(feature = "seaorm-sqlite")]
fn options_indicate_sqlite_memory(options: &sea_orm::sqlx::sqlite::SqliteConnectOptions) -> bool {
    use sea_orm::sqlx::ConnectOptions as _;
    if options.get_filename().as_os_str().is_empty() {
        return true;
    }
    // sqlx 对 `:memory:` 生成 `file:sqlx-in-memory-<n>` 占位文件名，直接调 `to_url_lossy()` 会因含冒号触发 URL 解析 panic；
    // 替换为无特殊字符的占位文件名不会改动 `in_memory` 标志，从而安全读取 `mode=memory`。
    let url = options.clone().filename("kxed_probe.db").to_url_lossy();
    url.query_pairs()
        .any(|(key, value)| key == "mode" && value == "memory")
}

/// 两步判定 `url` 是否指向进程内 SQLite 内存库：连接选项已能看出则直接返回；看不出再以只读不建文件方式查 `pragma_database_list`。
pub(crate) fn sqlite_url_locality(url: &str) -> ConnectionLocality {
    #[cfg(feature = "seaorm-sqlite")]
    {
        if !url.starts_with("sqlite:") {
            return ConnectionLocality::Shared;
        }
        let Ok(options) = url.parse::<sea_orm::sqlx::sqlite::SqliteConnectOptions>() else {
            return ConnectionLocality::Shared;
        };
        if options_indicate_sqlite_memory(&options) {
            return ConnectionLocality::ProcessLocal;
        }
        probe_sqlite_options_locality(options)
    }
    #[cfg(not(feature = "seaorm-sqlite"))]
    {
        let _ = url;
        ConnectionLocality::Shared
    }
}

/// 判断 `url` 是否确认指向无文件 SQLite 内存/临时库（只读且不创建磁盘文件）。
pub(crate) fn is_sqlite_memory(url: &str) -> bool {
    sqlite_url_locality(url).is_process_local()
}

/// 异步两步判定已建立的 [`DatabaseConnection`] 是否为进程内内存 SQLite 数据库。
/// 连接选项能看出是内存库时直接返回 `ProcessLocal`；看不出时查 `pragma_database_list`；探测超时或失败返回 `Indeterminate`。
pub(crate) async fn connection_locality_async(database: &DatabaseConnection) -> ConnectionLocality {
    #[cfg(feature = "seaorm-sqlite")]
    if matches!(
        database.inner,
        sea_orm::DatabaseConnectionType::SqlxSqlitePoolConnection(_)
    ) {
        let pool = database.get_sqlite_connection_pool();
        if options_indicate_sqlite_memory(pool.connect_options().as_ref()) {
            return ConnectionLocality::ProcessLocal;
        }
        return probe_pool_locality(pool).await;
    }
    let _ = database;
    ConnectionLocality::Shared
}

/// 同步两步判定已建立的 [`DatabaseConnection`] 是否绑定进程内内存 SQLite 数据库。
/// SQLite 文件库、PostgreSQL、MySQL、TiDB 以及未连接占位句柄返回 `Shared`；探测超时或失败返回 `Indeterminate`（不放行）。
pub fn connection_locality(database: &DatabaseConnection) -> ConnectionLocality {
    #[cfg(feature = "seaorm-sqlite")]
    if matches!(
        database.inner,
        sea_orm::DatabaseConnectionType::SqlxSqlitePoolConnection(_)
    ) {
        let pool = database.get_sqlite_connection_pool();
        if options_indicate_sqlite_memory(pool.connect_options().as_ref()) {
            return ConnectionLocality::ProcessLocal;
        }
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            if handle.runtime_flavor() == tokio::runtime::RuntimeFlavor::MultiThread {
                return tokio::task::block_in_place(|| {
                    handle.block_on(connection_locality_async(database))
                });
            }
            if pool.is_closed() {
                return ConnectionLocality::Indeterminate(
                    "sqlite connection pool is closed".to_string(),
                );
            }
            if let Some(mut conn) = pool.try_acquire() {
                return run_isolated_probe(async move {
                    let row = sea_orm::sqlx::query(PRAGMA_MAIN_FILE_SQL)
                        .fetch_optional(&mut *conn)
                        .await;
                    drop(conn);
                    tokio::task::yield_now().await;
                    parse_pragma_file(row)
                });
            }
            return probe_sqlite_options_locality(pool.connect_options().as_ref().clone());
        }
        let pool = pool.clone();
        return run_isolated_probe(async move { probe_pool_locality(&pool).await });
    }
    let _ = database;
    ConnectionLocality::Shared
}

/// 返回连接进程内判定结果：`Ok(true)` 确定进程内，`Ok(false)` 确定共享，`Err(reason)` 探测超时或失败无法确认。
pub fn check_connection_process_local(database: &DatabaseConnection) -> Result<bool, String> {
    connection_locality(database).into_check_result()
}

/// 同步判定已建立的 [`DatabaseConnection`] 在多进程下是否应被视为进程本地（fail-closed：确定内存库或无法确认均返回 `true`）。
pub fn is_connection_process_local(database: &DatabaseConnection) -> bool {
    connection_locality(database).blocks_multi_process()
}

#[cfg(feature = "seaorm-sqlite")]
const PRAGMA_MAIN_FILE_SQL: &str = "SELECT file FROM pragma_database_list WHERE name = 'main'";

#[cfg(feature = "seaorm-sqlite")]
fn parse_pragma_file(
    row: Result<Option<sea_orm::sqlx::sqlite::SqliteRow>, sea_orm::sqlx::Error>,
) -> ConnectionLocality {
    use sea_orm::sqlx::Row as _;
    let row = match row {
        Ok(Some(row)) => row,
        Ok(None) => {
            return ConnectionLocality::Indeterminate(
                "pragma_database_list returned no `main` database row".to_string(),
            );
        }
        Err(err) => {
            return ConnectionLocality::Indeterminate(format!(
                "pragma_database_list query failed: {err}"
            ));
        }
    };
    match row.try_get::<Option<String>, _>(0) {
        Ok(file) if file.as_deref().is_none_or(str::is_empty) => ConnectionLocality::ProcessLocal,
        Ok(_) => ConnectionLocality::Shared,
        Err(err) => ConnectionLocality::Indeterminate(format!(
            "failed to read `file` column from pragma_database_list: {err}"
        )),
    }
}

#[cfg(feature = "seaorm-sqlite")]
async fn probe_pool_locality(pool: &sea_orm::sqlx::SqlitePool) -> ConnectionLocality {
    let query = async {
        let mut conn = match pool.acquire().await {
            Ok(conn) => conn,
            Err(err) => {
                return ConnectionLocality::Indeterminate(format!(
                    "failed to acquire sqlite connection for probe: {err}"
                ));
            }
        };
        let row = sea_orm::sqlx::query(PRAGMA_MAIN_FILE_SQL)
            .fetch_optional(&mut *conn)
            .await;
        drop(conn);
        tokio::task::yield_now().await;
        parse_pragma_file(row)
    };
    match tokio::time::timeout(PROBE_TIMEOUT, query).await {
        Ok(locality) => locality,
        Err(_) => {
            let reason = format!(
                "pragma_database_list probe timed out after {}ms (connection pool may be exhausted)",
                PROBE_TIMEOUT.as_millis()
            );
            tracing::debug!(reason = %reason, "sqlite pragma_database_list probe timed out");
            ConnectionLocality::Indeterminate(reason)
        }
    }
}

#[cfg(feature = "seaorm-sqlite")]
fn probe_sqlite_options_locality(
    options: sea_orm::sqlx::sqlite::SqliteConnectOptions,
) -> ConnectionLocality {
    let options = options.read_only(true).create_if_missing(false);
    run_isolated_probe(async move {
        use sea_orm::sqlx::Connection as _;
        let mut conn = match sea_orm::sqlx::SqliteConnection::connect_with(&options).await {
            Ok(conn) => conn,
            Err(err) if is_sqlite_cantopen(&err) => return ConnectionLocality::Shared,
            Err(err) => {
                return ConnectionLocality::Indeterminate(format!(
                    "failed to open sqlite connection for probe: {err}"
                ));
            }
        };
        let row = sea_orm::sqlx::query(PRAGMA_MAIN_FILE_SQL)
            .fetch_optional(&mut conn)
            .await;
        let _ = conn.close().await;
        parse_pragma_file(row)
    })
}

/// SQLite 扩展错误码低 8 位主码：14 为 `SQLITE_CANTOPEN`（磁盘路径不存在或无法打开，表明非内存库）。
#[cfg(feature = "seaorm-sqlite")]
fn is_sqlite_cantopen(error: &sea_orm::sqlx::Error) -> bool {
    error
        .as_database_error()
        .and_then(|db_err| db_err.code())
        .and_then(|code| code.parse::<u32>().ok())
        .is_some_and(|code| (code & 0xff) == 14)
}

#[cfg(feature = "seaorm-sqlite")]
fn run_isolated_probe<F>(future: F) -> ConnectionLocality
where
    F: std::future::Future<Output = ConnectionLocality> + Send + 'static,
{
    let run = move || -> ConnectionLocality {
        let Ok(rt) = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
        else {
            return ConnectionLocality::Indeterminate("failed to build probe runtime".into());
        };
        rt.block_on(async move {
            tokio::time::timeout(PROBE_TIMEOUT, future)
                .await
                .unwrap_or_else(|_| {
                    ConnectionLocality::Indeterminate(format!(
                        "pragma_database_list probe timed out after {}ms",
                        PROBE_TIMEOUT.as_millis()
                    ))
                })
        })
    };
    if tokio::runtime::Handle::try_current().is_ok() {
        std::thread::spawn(run).join().unwrap_or_else(|_| {
            ConnectionLocality::Indeterminate("sqlite locality probe worker thread panicked".into())
        })
    } else {
        run()
    }
}

/// 统一判定已注册 [`crate::seaorm::SeaOrmPlugin`] 的主库共享性（优先看注入连接的实际共享性，否则看 `database.url`）。
pub fn database_locality(probe: &ProcessLocalProbe) -> PluginResult<ConnectionLocality> {
    if let Some(supplied) = probe.published::<SuppliedDatabaseProcessLocal>().last() {
        return Ok(supplied.0.clone());
    }
    Ok(probe.config::<DatabaseConfig>()?.locality())
}

/// 统一检查已注册 [`crate::seaorm::SeaOrmPlugin`] 的主库是否为进程内：`Ok(true)` 内存库，`Ok(false)` 共享，`Err(reason)` 无法确认。
pub fn check_database_process_local(
    probe: &ProcessLocalProbe,
) -> PluginResult<Result<bool, String>> {
    Ok(database_locality(probe)?.into_check_result())
}

/// 统一判定已注册 [`crate::seaorm::SeaOrmPlugin`] 的主库在多进程下是否应被视为进程内（fail-closed）。
pub fn database_is_process_local(probe: &ProcessLocalProbe) -> PluginResult<bool> {
    Ok(database_locality(probe)?.blocks_multi_process())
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
#[path = "memory_tests.rs"]
mod memory_tests;
