use sea_orm::{ConnectionTrait, DbBackend, DbErr, Statement, Value};

/// 连接当前所在库的身份，用来判断两个连接是否指向同一个库：PostgreSQL 是 `current_database()`，MySQL 与 TiDB 是 `DATABASE()`，SQLite 是主库文件路径。
/// 内存 SQLite 没有文件名、MySQL 连接没选库时 `DATABASE()` 为空，两者都返回 `None`。
/// 只比较库名，不比较服务器：两台服务器上的同名库无法区分，要区分服务器用 [`server_identity`]。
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

/// 连接所在的服务器与库，不涉及具体的表，供两个连接池比对是否连着同一个库：MySQL 与 [`table_identity`] 同为 `@@server_uuid` 与库名，
/// PostgreSQL 取库名与集群的 `system_identifier`；TiDB 的 `server_uuid` 是固定全零值，没有表时找不到集群内唯一的值，只取库名。
/// SQLite 取主库文件；内存 SQLite 与没选库的 MySQL 连接返回 `None`。
pub async fn server_identity<C: ConnectionTrait>(connection: &C) -> Result<Option<String>, DbErr> {
    let backend = connection.get_database_backend();
    let sql = match backend {
        DbBackend::Postgres => POSTGRES_SERVER,
        DbBackend::MySql if is_tidb(connection).await? => TIDB_SERVER,
        DbBackend::MySql => MYSQL_TABLE,
        _ => SQLITE_FILE,
    };
    first_text(connection, Statement::from_string(backend, sql)).await
}

const TIDB: &str = "tidb:";

/// 连接按自己的当前库（PostgreSQL 按 search_path）解析到的那张 `table` 的身份，供 [`same_table`] 比对调用方事务：
/// PostgreSQL 取库名、集群的 `system_identifier` 与表 OID；MySQL 取 `@@server_uuid` 与库名；TiDB 改取库名与 `TIDB_TABLE_ID`，没有集群标识，两个集群上的同名库无法区分，由部署保证。
/// SQLite 取主库文件，内存库与没选库的 MySQL 连接返回 `None`；MySQL 协议先查一次 `VERSION()` 区分 TiDB。给 plugin 作者的 SPI，facade 不导出。
pub async fn table_identity<C: ConnectionTrait>(
    connection: &C,
    table: &str,
) -> Result<Option<String>, DbErr> {
    if connection.get_database_backend() != DbBackend::MySql {
        return caller_identity(connection, table, false).await;
    }
    let tidb = is_tidb(connection).await?;
    caller_identity(connection, table, tidb).await
}

async fn is_tidb<C: ConnectionTrait>(connection: &C) -> Result<bool, DbErr> {
    let statement = Statement::from_string(DbBackend::MySql, VERSION);
    let version = first_text(connection, statement).await?;
    Ok(version.is_some_and(|version| version.contains("TiDB")))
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

// Fly 的 `fly_users` 身份查询是这几条的副本，两侧用例逐字核对同目录的 `table_identity.txt`，改比法时先改它。
const POSTGRES_TABLE: &str = "SELECT concat(current_database(), '/', (SELECT system_identifier FROM pg_control_system()), '/', to_regclass($1)::oid)";
const TIDB_TABLE: &str = "SELECT CAST(CONCAT('tidb:', DATABASE(), '/', TIDB_TABLE_ID) AS CHAR) FROM information_schema.TABLES WHERE TABLE_SCHEMA = DATABASE() AND TABLE_NAME = ?";
const MYSQL_TABLE: &str = "SELECT CAST(CONCAT('mysql:', @@server_uuid, '/', DATABASE()) AS CHAR)";
const SQLITE_FILE: &str = "SELECT file FROM pragma_database_list WHERE name = 'main'";
const VERSION: &str = "SELECT CAST(VERSION() AS CHAR)";
const POSTGRES_SERVER: &str =
    "SELECT concat(current_database(), '/', (SELECT system_identifier FROM pg_control_system()))";
const TIDB_SERVER: &str = "SELECT CAST(CONCAT('tidb:', DATABASE()) AS CHAR)";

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

#[cfg(test)]
mod tests {
    use super::{MYSQL_TABLE, POSTGRES_TABLE, SQLITE_FILE, TIDB_TABLE, VERSION};

    /// Fly 不依赖 kxed-core，`fly_users` 的身份查询只能复制；这里与 Fly 一侧的用例核对同一份清单。
    #[test]
    fn the_table_queries_match_the_shared_list() {
        let listed: Vec<(&str, &str)> = include_str!("table_identity.txt")
            .lines()
            .map(|line| line.split_once(' ').expect("`<name> <sql>`"))
            .collect();
        let used = [
            ("postgres", POSTGRES_TABLE),
            ("tidb", TIDB_TABLE),
            ("mysql", MYSQL_TABLE),
            ("sqlite", SQLITE_FILE),
            ("version", VERSION),
        ];
        assert_eq!(listed, used);
    }
}
