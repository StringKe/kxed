use super::dialect::PoolDialectHandle;
use crate::seaorm::config::{TiDbSessionPresetConfig, is_postgres};
use sea_orm::ConnectOptions;
use std::time::Duration;

#[cfg(feature = "seaorm-mysql")]
use super::dialect::{MYSQL_DIALECT_UNKNOWN, classify_mysql_dialect, is_tidb_dialect};
#[cfg(feature = "seaorm-mysql")]
use super::tidb_preset::{TidbPresetRuntime, apply_and_verify};

pub(crate) const MYSQL_SESSION_TIME_ZONE_SQL: &str = "SET SESSION time_zone = '+00:00'";
pub(crate) const TIDB_RESET_SNAPSHOT_SQL: &str = "SET SESSION tidb_snapshot = ''";
#[cfg(feature = "seaorm-mysql")]
const MYSQL_DIALECT_PROBE_SQL: &str = "SELECT CAST(@@version AS CHAR)";

/// 归还检查的结论；`Transaction`、`ReadOnly`、`DirtySession` 正常关闭连接，`Quarantined` 立即硬关闭连接不回池。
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
    #[cfg_attr(not(feature = "seaorm-mysql"), allow(dead_code))]
    DirtySession,
    Quarantined,
}

/// 给连接池装上限时的归还检查与语句期限：被取消的 `BEGIN` 在服务端开启的事务不随连接回池，超过 `limit` 不应答的连接直接硬关闭。
/// `statement_timeout` 在 PostgreSQL 上是连接参数，在 MySQL 与 TiDB 上是建连时设置的 `max_execution_time`，SQLite 不生效。
/// 每个 backend 只能有一组 `map_sqlx_*_pool_opts` 回调，自建连接池用它代替自己的钩子。
pub fn bound_release(
    options: &mut ConnectOptions,
    limit: Duration,
    statement_timeout: Option<Duration>,
) {
    let _ = install_with_dialect(
        options,
        limit,
        false,
        statement_timeout,
        TiDbSessionPresetConfig::default(),
    );
}

#[cfg_attr(
    not(any(feature = "seaorm-postgres", feature = "seaorm-mysql")),
    allow(unused_variables)
)]
pub(crate) fn install_with_dialect(
    options: &mut ConnectOptions,
    limit: Duration,
    writable: bool,
    statement_timeout: Option<Duration>,
    tidb_session_preset: TiDbSessionPresetConfig,
) -> PoolDialectHandle {
    let dialect_handle = PoolDialectHandle::new(tidb_session_preset);
    if let Some(timeout) = statement_timeout.filter(|_| is_postgres(options.get_url())) {
        options.statement_timeout(timeout);
    }
    #[cfg(feature = "seaorm-postgres")]
    options.map_sqlx_postgres_pool_opts(move |pool| {
        pool.after_release(move |connection, meta| {
            Box::pin(bounded_release(
                limit,
                release_postgres(connection, meta.age, writable),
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
        let dialect = dialect_handle.state();
        let preset = dialect_handle.preset();
        options.on_mysql_ping_discard(|| closed("error"));
        options.map_sqlx_mysql_pool_opts(move |pool| {
            let release_dialect = dialect.clone();
            let connect_dialect = dialect.clone();
            let connect_preset = preset.clone();
            let session = session.clone();
            pool.after_release(move |connection, meta| {
                let is_tidb =
                    is_tidb_dialect(release_dialect.load(std::sync::atomic::Ordering::Acquire));
                Box::pin(bounded_release(
                    limit,
                    super::mysql_release::release_mysql(
                        connection,
                        meta.age,
                        writable,
                        is_tidb,
                        super::mysql_release::global_mysql_release_state(),
                    ),
                ))
            })
            .after_connect(move |connection, _| {
                let session = session.clone();
                let dialect = connect_dialect.clone();
                let preset = connect_preset.clone();
                Box::pin(init_mysql_session(connection, session, dialect, preset))
            })
        });
    }
    #[cfg(feature = "seaorm-sqlite")]
    options.map_sqlx_sqlite_pool_opts(move |pool| {
        pool.after_release(move |connection, meta| {
            Box::pin(bounded_release(limit, release_sqlite(connection, meta.age)))
        })
    });
    dialect_handle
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
                format!(
                    "connection release check timed out after {limit:?}; the server is probably still running a statement its caller gave up on"
                ),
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
        Ok(Released::DirtySession) => {
            closed("dirty_session");
            Ok(false)
        }
        Ok(Released::Quarantined) => {
            closed("quarantined");
            Err(sea_orm::SqlxError::Io(std::io::Error::new(
                std::io::ErrorKind::ConnectionAborted,
                "quarantined transaction connection discarded",
            )))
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
    age: Duration,
    writable: bool,
) -> Result<Released, sea_orm::SqlxError> {
    use sea_orm::sqlx::{Connection, Row};
    let now = std::time::Instant::now();
    if (connection.is_in_transaction() || connection.should_flush())
        && super::quarantine::postgres().take_if_predates(age, now)
    {
        return Ok(Released::Quarantined);
    }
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

/// MySQL 与 TiDB 建连时统一设置 UTC 会话时区、按需应用 `max_execution_time`，并在连接池首次建连时探测是否为 TiDB；若命名连接启用了 TiDB 会话预设，则每次建连与重连均设置并读回校验。
#[cfg(feature = "seaorm-mysql")]
async fn init_mysql_session(
    connection: &mut sea_orm::sqlx::MySqlConnection,
    statement_timeout: Option<std::sync::Arc<str>>,
    dialect: std::sync::Arc<std::sync::atomic::AtomicU8>,
    preset: std::sync::Arc<TidbPresetRuntime>,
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
    if preset.is_enabled() {
        apply_and_verify(connection, &dialect, &preset).await?;
    } else if dialect.load(Ordering::Acquire) == MYSQL_DIALECT_UNKNOWN {
        let row = sea_orm::sqlx::raw_sql(MYSQL_DIALECT_PROBE_SQL)
            .fetch_one(&mut *connection)
            .await?;
        let version = row.try_get::<String, _>(0)?;
        let _ = dialect.compare_exchange(
            MYSQL_DIALECT_UNKNOWN,
            classify_mysql_dialect(&version),
            Ordering::AcqRel,
            Ordering::Acquire,
        );
    }
    Ok(())
}

/// sqlx-sqlite 的 worker 自己回滚未确认的 `BEGIN`，这里只需确认 worker 仍在应答；被隔离的未结束事务直接硬关闭。
#[cfg(feature = "seaorm-sqlite")]
pub(crate) async fn release_sqlite(
    connection: &mut sea_orm::sqlx::SqliteConnection,
    age: Duration,
) -> Result<Released, sea_orm::SqlxError> {
    use sea_orm::sqlx::Connection;
    let now = std::time::Instant::now();
    if connection.is_in_transaction() && super::quarantine::sqlite().take_if_predates(age, now) {
        return Ok(Released::Quarantined);
    }
    connection.ping().await.map(|()| Released::Clean)
}
