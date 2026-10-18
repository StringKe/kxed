use crate::AsConnection;
use sea_orm::{ConnectionTrait, DbBackend, DbErr, Statement};

/// PostgreSQL 的 DDL 等锁上限：业务事务持有表锁时启动在这之后失败并 fail-closed，
/// 而不是让排在锁队列里的 DDL 阻塞此后全部写入。
const DDL_LOCK_TIMEOUT: &str = "5s";

/// 每次启动都执行的建表先只读目录：`probes` 是逐表 `SELECT <全部列> FROM <表> WHERE 1 = 0`，`indexes` 是全部索引名。
/// 返回 `true` 时结构完整，调用方跳过 DDL：PostgreSQL 的 `CREATE INDEX IF NOT EXISTS` 无事可做也先拿表锁，
/// MySQL 的 `CREATE TABLE IF NOT EXISTS` 要等写事务的 metadata lock，都会与业务写入排队。
pub async fn schema_current(
    db: &impl AsConnection,
    probes: &[impl AsRef<str>],
    indexes: &[impl AsRef<str>],
) -> Result<bool, DbErr> {
    let db = db.as_connection();
    for probe in probes {
        if db.execute_unprepared(probe.as_ref()).await.is_err() {
            return Ok(false);
        }
    }
    if indexes.is_empty() {
        return Ok(true);
    }
    let names = indexes
        .iter()
        .map(|name| format!("'{}'", name.as_ref()))
        .collect::<Vec<_>>()
        .join(", ");
    let backend = db.get_database_backend();
    let sql = match backend {
        DbBackend::Postgres => format!(
            "SELECT COUNT(*) FROM pg_indexes WHERE schemaname = current_schema() AND indexname IN ({names})"
        ),
        DbBackend::Sqlite => {
            format!("SELECT COUNT(*) FROM sqlite_master WHERE type = 'index' AND name IN ({names})")
        }
        _ => format!(
            "SELECT COUNT(DISTINCT index_name) FROM information_schema.statistics \
             WHERE table_schema = DATABASE() AND index_name IN ({names})"
        ),
    };
    let found = match db
        .query_one_raw(Statement::from_string(backend, sql))
        .await?
    {
        Some(row) => row.try_get_by_index::<i64>(0)?,
        None => 0,
    };
    Ok(found == indexes.len() as i64)
}

/// PostgreSQL 上执行 DDL 前在同一事务里调用：先设 `lock_timeout`，再取事务级 advisory lock 串行化同时启动的进程。
pub async fn lock_for_ddl(transaction: &impl AsConnection, key: (i32, i32)) -> Result<(), DbErr> {
    let transaction = transaction.as_connection();
    transaction
        .execute_unprepared(&format!("SET LOCAL lock_timeout = '{DDL_LOCK_TIMEOUT}'"))
        .await?;
    transaction
        .execute_unprepared(&format!(
            "SELECT pg_advisory_xact_lock({}, {})",
            key.0, key.1
        ))
        .await?;
    Ok(())
}
