use sea_orm::{ConnectionTrait, DbBackend, DbErr, Statement};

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
        _ => "SELECT file FROM pragma_database_list WHERE name = 'main'",
    };
    let row = connection
        .query_one_raw(Statement::from_string(backend, sql))
        .await?;
    let identity = match row {
        Some(row) => row.try_get_by_index::<Option<String>>(0)?,
        None => None,
    };
    Ok(identity.filter(|identity| !identity.is_empty()))
}
