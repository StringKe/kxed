use sea_orm::{ConnectionTrait, DbBackend, DbErr, Statement, Value};

/// 连接当前所在库的身份，用来判断两个连接是否指向同一个库：PostgreSQL 是 `current_database()`，MySQL 与 TiDB 是 `DATABASE()`，SQLite 是主库文件路径。
/// 内存 SQLite 没有文件名、MySQL 连接没选库时 `DATABASE()` 为空，两者都返回 `None`。
/// 只比较库名，不比较服务器：两台服务器上的同名库无法区分。
pub async fn database_identity<C: ConnectionTrait>(
    connection: &C,
) -> Result<Option<String>, DbErr> {
    let backend = connection.get_database_backend();
    let sql = match backend {
        DbBackend::Postgres => "SELECT CAST(current_database() AS TEXT)",
        DbBackend::MySql => "SELECT DATABASE()",
        _ => SQLITE_FILE,
    };
    first_text(connection, Statement::from_string(backend, sql)).await
}

const TIDB: &str = "tidb:";

/// 连接按自己的当前库（PostgreSQL 按 search_path）解析到的那张 `table` 的身份，供 [`same_table`] 比对调用方事务：
/// PostgreSQL 取库名与表 OID；MySQL 取 `@@server_uuid` 与库名；TiDB 的 `server_uuid` 是固定全零值，改取库名与集群内唯一的 `TIDB_TABLE_ID`。
/// SQLite 取主库文件，内存库返回 `None`；MySQL 连接没选库时同样返回 `None`。MySQL 协议的连接会先查一次 `VERSION()` 区分 TiDB。
pub async fn table_identity<C: ConnectionTrait>(
    connection: &C,
    table: &str,
) -> Result<Option<String>, DbErr> {
    if connection.get_database_backend() != DbBackend::MySql {
        return caller_identity(connection, table, false).await;
    }
    let version = first_text(
        connection,
        Statement::from_string(DbBackend::MySql, "SELECT CAST(VERSION() AS CHAR)"),
    )
    .await?;
    let tidb = version.is_some_and(|version| version.contains("TiDB"));
    caller_identity(connection, table, tidb).await
}

/// 调用方连接与 `expected`（[`table_identity`] 的结果）是否指向同一张表，调用方一侧只发一条查询。
/// 两侧都取到身份时比较；两侧都取不到只在 SQLite 上成立（内存库没有文件名，不比对）；只有一侧取到按不同的库处理。
pub async fn same_table<C: ConnectionTrait>(
    connection: &C,
    table: &str,
    expected: Option<&str>,
) -> Result<bool, DbErr> {
    let tidb = expected.is_some_and(|expected| expected.starts_with(TIDB));
    let caller = caller_identity(connection, table, tidb).await?;
    Ok(match (expected, caller.as_deref()) {
        (Some(expected), Some(caller)) => expected == caller,
        (None, None) => connection.get_database_backend() == DbBackend::Sqlite,
        _ => false,
    })
}

async fn caller_identity<C: ConnectionTrait>(
    connection: &C,
    table: &str,
    tidb: bool,
) -> Result<Option<String>, DbErr> {
    let backend = connection.get_database_backend();
    let table = [Value::from(table)];
    let statement = match backend {
        DbBackend::Postgres => Statement::from_sql_and_values(backend, POSTGRES_TABLE, table),
        DbBackend::MySql if tidb => Statement::from_sql_and_values(backend, TIDB_TABLE, table),
        DbBackend::MySql => Statement::from_string(backend, MYSQL_TABLE),
        _ => Statement::from_string(backend, SQLITE_FILE),
    };
    first_text(connection, statement).await
}

const POSTGRES_TABLE: &str = "SELECT concat(current_database(), '/', to_regclass($1)::oid)";
const TIDB_TABLE: &str = "SELECT CAST(CONCAT('tidb:', DATABASE(), '/', TIDB_TABLE_ID) AS CHAR) FROM information_schema.TABLES WHERE TABLE_SCHEMA = DATABASE() AND TABLE_NAME = ?";
const MYSQL_TABLE: &str = "SELECT CAST(CONCAT('mysql:', @@server_uuid, '/', DATABASE()) AS CHAR)";
const SQLITE_FILE: &str = "SELECT file FROM pragma_database_list WHERE name = 'main'";

async fn first_text<C: ConnectionTrait>(
    connection: &C,
    statement: Statement,
) -> Result<Option<String>, DbErr> {
    let identity = match connection.query_one_raw(statement).await? {
        Some(row) => row.try_get_by_index::<Option<String>>(0)?,
        None => None,
    };
    Ok(identity.filter(|identity| !identity.is_empty()))
}
