use crate::seaorm::config::is_postgres;
use sea_orm::ConnectOptions;
use std::time::Duration;

#[cfg(any(feature = "seaorm-mysql", all(test, feature = "seaorm-sqlite")))]
pub(crate) const MYSQL_SESSION_TIME_ZONE_SQL: &str = "SET SESSION time_zone = '+00:00'";
#[cfg(any(feature = "seaorm-mysql", all(test, feature = "seaorm-sqlite")))]
pub(crate) const TIDB_RESET_SNAPSHOT_SQL: &str = "SET SESSION tidb_snapshot = ''";
#[cfg(feature = "seaorm-mysql")]
const MYSQL_DIALECT_PROBE_SQL: &str = "SELECT CAST(@@version AS CHAR)";
#[cfg(feature = "seaorm-mysql")]
const MYSQL_DIALECT_UNKNOWN: u8 = 0;
#[cfg(any(feature = "seaorm-mysql", all(test, feature = "seaorm-sqlite")))]
pub(crate) const MYSQL_DIALECT_MYSQL: u8 = 1;
#[cfg(any(feature = "seaorm-mysql", all(test, feature = "seaorm-sqlite")))]
pub(crate) const MYSQL_DIALECT_TIDB: u8 = 2;

#[cfg(any(feature = "seaorm-mysql", all(test, feature = "seaorm-sqlite")))]
pub(crate) fn classify_mysql_dialect(version: &str) -> u8 {
    match kxed_core::audit::SqlDialect::from_mysql_version(version) {
        kxed_core::audit::SqlDialect::TiDb => MYSQL_DIALECT_TIDB,
        _ => MYSQL_DIALECT_MYSQL,
    }
}

/// 归还检查的结论；`Transaction` 与 `ReadOnly` 让 SQLx 关闭连接而不是放回池里。
#[cfg(any(
    feature = "seaorm-postgres",
    feature = "seaorm-mysql",
    feature = "seaorm-sqlite"
))]
#[cfg_attr(not(feature = "seaorm-postgres"), allow(dead_code))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Released {
    Clean,
    Transaction,
    ReadOnly,
}

/// 给连接池装上限时的归还检查与语句期限：被取消的 `BEGIN` 在服务端开启的事务不随连接回池，超过 `limit` 不应答的连接直接硬关闭。
/// `statement_timeout` 在 PostgreSQL 上是连接参数，在 MySQL 与 TiDB 上是建连时设置的 `max_execution_time`，SQLite 不生效。
/// 每个 backend 只能有一组 `map_sqlx_*_pool_opts` 回调，自建连接池用它代替自己的钩子。
pub fn bound_release(
    options: &mut ConnectOptions,
    limit: Duration,
    statement_timeout: Option<Duration>,
) {
    install(options, limit, false, statement_timeout);
}

#[cfg_attr(
    not(any(feature = "seaorm-postgres", feature = "seaorm-mysql")),
    allow(unused_variables)
)]
pub(crate) fn install(
    options: &mut ConnectOptions,
    limit: Duration,
    writable: bool,
    statement_timeout: Option<Duration>,
) {
    if let Some(timeout) = statement_timeout.filter(|_| is_postgres(options.get_url())) {
        options.statement_timeout(timeout);
    }
    #[cfg(feature = "seaorm-postgres")]
    options.map_sqlx_postgres_pool_opts(move |pool| {
        pool.after_release(move |connection, _| {
            Box::pin(bounded_release(
                limit,
                release_postgres(connection, writable),
            ))
        })
    });
    #[cfg(feature = "seaorm-mysql")]
    {
        let session = statement_timeout.map(|timeout| {
            std::sync::Arc::<str>::from(format!(
                "SET SESSION max_execution_time = {}",
                timeout.as_millis()
            ))
        });
        let dialect = std::sync::Arc::new(std::sync::atomic::AtomicU8::new(MYSQL_DIALECT_UNKNOWN));
        options.map_sqlx_mysql_pool_opts(move |pool| {
            let release_dialect = dialect.clone();
            let connect_dialect = dialect.clone();
            let session = session.clone();
            pool.after_release(move |connection, _| {
                let is_tidb = release_dialect.load(std::sync::atomic::Ordering::Acquire)
                    == MYSQL_DIALECT_TIDB;
                Box::pin(bounded_release(
                    limit,
                    release_mysql(connection, writable, is_tidb),
                ))
            })
            .after_connect(move |connection, _| {
                let session = session.clone();
                let dialect = connect_dialect.clone();
                Box::pin(init_mysql_session(connection, session, dialect))
            })
        });
    }
    #[cfg(feature = "seaorm-sqlite")]
    options.map_sqlx_sqlite_pool_opts(move |pool| {
        pool.after_release(move |connection, _| {
            Box::pin(bounded_release(limit, release_sqlite(connection)))
        })
    });
}

/// SQLx 在 `after_release` 之后仍做一次无期限的归还 ping；这里先在期限内筛掉不应答的连接，超时返回错误让 SQLx 硬关闭，跳过它的 ping 与需要对端应答的正常关闭。被关闭的连接在服务端可能仍在执行被取消的语句，按原因计数。
#[cfg(any(
    feature = "seaorm-postgres",
    feature = "seaorm-mysql",
    feature = "seaorm-sqlite"
))]
pub(crate) async fn bounded_release(
    limit: Duration,
    check: impl std::future::Future<Output = Result<Released, sea_orm::SqlxError>>,
) -> Result<bool, sea_orm::SqlxError> {
    let verdict = match tokio::time::timeout(limit, check).await {
        Ok(verdict) => verdict,
        Err(_) => {
            closed("timeout");
            return Err(sea_orm::SqlxError::Io(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                "connection release check timed out",
            )));
        }
    };
    match verdict {
        Ok(Released::Clean) => Ok(true),
        Ok(Released::Transaction) => {
            closed("transaction");
            Ok(false)
        }
        Ok(Released::ReadOnly) => {
            closed("read_only");
            Ok(false)
        }
        Err(error) => {
            closed("error");
            Err(error)
        }
    }
}

#[cfg(any(
    feature = "seaorm-postgres",
    feature = "seaorm-mysql",
    feature = "seaorm-sqlite"
))]
fn closed(reason: &'static str) {
    metrics::counter!("kxed_database_release_close_total", "reason" => reason).increment(1);
}

/// simple query 协议下事务外语句自成事务，两个时刻相同；不同说明被取消的 `BEGIN` 已开了事务而 SQLx 没计深度。
/// 不用 ROLLBACK：事务外执行会产生 WARNING notice。
#[cfg(feature = "seaorm-postgres")]
async fn release_postgres(
    connection: &mut sea_orm::sqlx::PgConnection,
    writable: bool,
) -> Result<Released, sea_orm::SqlxError> {
    use sea_orm::sqlx::Row;
    let row = sea_orm::sqlx::raw_sql("SELECT now() = statement_timestamp(), pg_is_in_recovery()")
        .fetch_one(connection)
        .await?;
    Ok(if !row.try_get::<bool, _>(0)? {
        Released::Transaction
    } else if writable && row.try_get::<bool, _>(1)? {
        Released::ReadOnly
    } else {
        Released::Clean
    })
}

/// MySQL 与 TiDB 建连时统一设置 UTC 会话时区、按需应用 `max_execution_time`，并在连接池首次建连时探测是否为 TiDB（使用独立查询避免触发方言检测代理标记）。
#[cfg(feature = "seaorm-mysql")]
async fn init_mysql_session(
    connection: &mut sea_orm::sqlx::MySqlConnection,
    statement_timeout: Option<std::sync::Arc<str>>,
    dialect: std::sync::Arc<std::sync::atomic::AtomicU8>,
) -> Result<(), sea_orm::SqlxError> {
    use sea_orm::sqlx::Row;
    use std::sync::atomic::Ordering;
    sea_orm::sqlx::raw_sql(MYSQL_SESSION_TIME_ZONE_SQL)
        .execute(&mut *connection)
        .await?;
    if let Some(statement) = statement_timeout {
        let statement = sea_orm::sqlx::AssertSqlSafe(statement);
        sea_orm::sqlx::raw_sql(statement)
            .execute(&mut *connection)
            .await?;
    }
    if dialect.load(Ordering::Acquire) == MYSQL_DIALECT_UNKNOWN {
        let row = sea_orm::sqlx::raw_sql(MYSQL_DIALECT_PROBE_SQL)
            .fetch_one(&mut *connection)
            .await?;
        let version = row.try_get::<String, _>(0)?;
        dialect.store(classify_mysql_dialect(&version), Ordering::Release);
    }
    Ok(())
}

/// ROLLBACK 结束被取消的 `BEGIN` 留下的事务，事务外执行是空操作；MySQL 与 TiDB 都没有不带副作用的事务状态查询。
/// TiDB 连接回池前额外重置会话级 `tidb_snapshot`，避免异常中断的历史快照读污染连接池；普通 MySQL 不支持该变量，严禁执行。
/// SQLx 的 ping 与预处理被取消时不登记待读的回包，之后每条语句读到上一条的回复；回读本次的序号对得上才算回包没有错位。
#[cfg(feature = "seaorm-mysql")]
async fn release_mysql(
    connection: &mut sea_orm::sqlx::MySqlConnection,
    writable: bool,
    is_tidb: bool,
) -> Result<Released, sea_orm::SqlxError> {
    use sea_orm::sqlx::Row;
    use std::sync::atomic::{AtomicI64, Ordering};
    static SEQUENCE: AtomicI64 = AtomicI64::new(1);
    sea_orm::sqlx::raw_sql("ROLLBACK")
        .execute(&mut *connection)
        .await?;
    if is_tidb {
        sea_orm::sqlx::raw_sql(TIDB_RESET_SNAPSHOT_SQL)
            .execute(&mut *connection)
            .await?;
    }
    let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let read_only = if writable {
        super::health::MYSQL_READ_ONLY_FLAG
    } else {
        "0"
    };
    let check = format!("SELECT CAST({sequence} AS SIGNED), {read_only}");
    let row = sea_orm::sqlx::raw_sql(sea_orm::sqlx::AssertSqlSafe(check))
        .fetch_one(connection)
        .await?;
    if row.try_get::<i64, _>(0)? != sequence {
        return Err(sea_orm::SqlxError::Protocol(
            "connection replies are out of sync".to_owned(),
        ));
    }
    Ok(if row.try_get::<i64, _>(1)? != 0 {
        Released::ReadOnly
    } else {
        Released::Clean
    })
}

/// sqlx-sqlite 的 worker 自己回滚未确认的 `BEGIN`，这里只需确认 worker 仍在应答。
#[cfg(feature = "seaorm-sqlite")]
pub(crate) async fn release_sqlite(
    connection: &mut sea_orm::sqlx::SqliteConnection,
) -> Result<Released, sea_orm::SqlxError> {
    use sea_orm::sqlx::Connection;
    connection.ping().await.map(|()| Released::Clean)
}
