use super::session::SessionHandle;
use sea_orm::DatabaseConnection;
use std::time::Instant;

#[cfg(any(feature = "seaorm-mysql", feature = "seaorm-postgres"))]
use sea_orm::SqlxError;
#[cfg(any(feature = "seaorm-mysql", feature = "seaorm-postgres"))]
use std::time::Duration;

#[cfg(any(feature = "seaorm-mysql", feature = "seaorm-postgres"))]
pub(super) const TERMINATE_GRACE: Duration = Duration::from_millis(500);
#[cfg(feature = "seaorm-mysql")]
pub(super) const MYSQL_SYNTAX_ERROR: u16 = 1064;

pub(super) enum ControlConn {
    #[cfg(feature = "seaorm-mysql")]
    MysqlPooled(sea_orm::sqlx::pool::PoolConnection<sea_orm::sqlx::MySql>),
    #[cfg(feature = "seaorm-mysql")]
    MysqlDirect(sea_orm::sqlx::MySqlConnection),
    #[cfg(feature = "seaorm-postgres")]
    PgPooled(sea_orm::sqlx::pool::PoolConnection<sea_orm::sqlx::Postgres>),
    #[cfg(feature = "seaorm-postgres")]
    PgDirect(sea_orm::sqlx::PgConnection),
    #[cfg(not(any(feature = "seaorm-mysql", feature = "seaorm-postgres")))]
    #[allow(dead_code)]
    Unavailable,
}

pub(super) enum CancelError {
    #[cfg_attr(
        not(any(feature = "seaorm-mysql", feature = "seaorm-postgres")),
        allow(dead_code)
    )]
    TimedOut,
    Failed {
        reason: String,
        conn: Option<ControlConn>,
    },
}

/// 优先从连接池非阻塞借用空闲连接发取消指令；池满或 `max_connections = 1` 时按池连接选项直连，避免自锁。
#[cfg_attr(
    not(any(feature = "seaorm-mysql", feature = "seaorm-postgres")),
    allow(unused_variables)
)]
pub(super) async fn cancel_in_flight(
    db: &DatabaseConnection,
    session: SessionHandle,
    deadline: Instant,
) -> Result<ControlConn, CancelError> {
    match session {
        #[cfg(feature = "seaorm-mysql")]
        SessionHandle::MySql {
            session_id,
            is_tidb,
        } => {
            let mut conn = acquire_mysql_control(db, deadline).await?;
            let rem = deadline.saturating_duration_since(Instant::now());
            if rem.is_zero() {
                close_control(Some(conn)).await;
                return Err(CancelError::TimedOut);
            }
            match tokio::time::timeout(rem, mysql_kill_query(&mut conn, session_id, is_tidb)).await
            {
                Ok(Ok(())) => Ok(conn),
                Ok(Err(error)) => Err(CancelError::Failed {
                    reason: format!("cancel query failed: {error}"),
                    conn: Some(conn),
                }),
                Err(_) => {
                    close_control(Some(conn)).await;
                    Err(CancelError::TimedOut)
                }
            }
        }
        #[cfg(feature = "seaorm-postgres")]
        SessionHandle::Postgres { pid } => {
            let mut conn = acquire_pg_control(db, deadline).await?;
            let rem = deadline.saturating_duration_since(Instant::now());
            if rem.is_zero() {
                close_control(Some(conn)).await;
                return Err(CancelError::TimedOut);
            }
            match tokio::time::timeout(rem, pg_cancel_backend(&mut conn, pid)).await {
                Ok(Ok(())) => Ok(conn),
                Ok(Err(error)) => Err(CancelError::Failed {
                    reason: format!("pg_cancel_backend failed: {error}"),
                    conn: Some(conn),
                }),
                Err(_) => {
                    close_control(Some(conn)).await;
                    Err(CancelError::TimedOut)
                }
            }
        }
        SessionHandle::Unsupported => Err(CancelError::Failed {
            reason: "backend does not support out-of-band query cancellation".to_owned(),
            conn: None,
        }),
    }
}

#[cfg(any(feature = "seaorm-mysql", feature = "seaorm-postgres"))]
pub(super) async fn acquire_control_for_session(
    db: &DatabaseConnection,
    session: SessionHandle,
    deadline: Instant,
) -> Result<ControlConn, CancelError> {
    match session {
        #[cfg(feature = "seaorm-mysql")]
        SessionHandle::MySql { .. } => acquire_mysql_control(db, deadline).await,
        #[cfg(feature = "seaorm-postgres")]
        SessionHandle::Postgres { .. } => acquire_pg_control(db, deadline).await,
        SessionHandle::Unsupported => Err(CancelError::Failed {
            reason: "backend does not support out-of-band session termination".to_owned(),
            conn: None,
        }),
    }
}

pub(super) async fn close_control(control: Option<ControlConn>) {
    let Some(conn) = control else {
        return;
    };
    match conn {
        #[cfg(feature = "seaorm-mysql")]
        ControlConn::MysqlDirect(c) => {
            let _ =
                tokio::time::timeout(TERMINATE_GRACE, sea_orm::sqlx::Connection::close(c)).await;
        }
        #[cfg(feature = "seaorm-postgres")]
        ControlConn::PgDirect(c) => {
            let _ =
                tokio::time::timeout(TERMINATE_GRACE, sea_orm::sqlx::Connection::close(c)).await;
        }
        #[cfg(feature = "seaorm-mysql")]
        ControlConn::MysqlPooled(c) => drop(c),
        #[cfg(feature = "seaorm-postgres")]
        ControlConn::PgPooled(c) => drop(c),
        #[cfg(not(any(feature = "seaorm-mysql", feature = "seaorm-postgres")))]
        ControlConn::Unavailable => {}
    }
}

#[cfg(feature = "seaorm-mysql")]
async fn acquire_mysql_control(
    db: &DatabaseConnection,
    deadline: Instant,
) -> Result<ControlConn, CancelError> {
    use sea_orm::sqlx::ConnectOptions;
    let pool = db.get_mysql_connection_pool();
    if let Some(conn) = pool.try_acquire() {
        return Ok(ControlConn::MysqlPooled(conn));
    }
    let rem = deadline.saturating_duration_since(Instant::now());
    if rem.is_zero() {
        return Err(CancelError::TimedOut);
    }
    let opts = pool.connect_options();
    match tokio::time::timeout(rem, (*opts).connect()).await {
        Ok(Ok(conn)) => Ok(ControlConn::MysqlDirect(conn)),
        Ok(Err(error)) => Err(CancelError::Failed {
            reason: format!("control connection failed: {error}"),
            conn: None,
        }),
        Err(_) => Err(CancelError::TimedOut),
    }
}

#[cfg(feature = "seaorm-mysql")]
async fn mysql_kill_query(
    conn: &mut ControlConn,
    session_id: u64,
    is_tidb: bool,
) -> Result<(), SqlxError> {
    if is_tidb {
        let tidb_sql = format!("KILL TIDB QUERY {session_id}");
        match exec_mysql_control(conn, &tidb_sql).await {
            Ok(()) => return Ok(()),
            Err(ref error) if is_mysql_error(error, MYSQL_SYNTAX_ERROR) => {}
            Err(error) => return Err(error),
        }
    }
    exec_mysql_control(conn, &format!("KILL QUERY {session_id}")).await
}

#[cfg(feature = "seaorm-mysql")]
pub(super) async fn exec_mysql_control(conn: &mut ControlConn, sql: &str) -> Result<(), SqlxError> {
    use sea_orm::sqlx::Executor;
    match conn {
        ControlConn::MysqlPooled(c) => c
            .execute(sea_orm::sqlx::AssertSqlSafe(sql.to_owned()))
            .await
            .map(|_| ()),
        ControlConn::MysqlDirect(c) => c
            .execute(sea_orm::sqlx::AssertSqlSafe(sql.to_owned()))
            .await
            .map(|_| ()),
        #[cfg(feature = "seaorm-postgres")]
        _ => Ok(()),
    }
}

#[cfg(feature = "seaorm-mysql")]
pub(super) fn is_mysql_error(error: &SqlxError, code: u16) -> bool {
    match error {
        SqlxError::Database(db) => db
            .try_downcast_ref::<sea_orm::sqlx::mysql::MySqlDatabaseError>()
            .is_some_and(|e| e.number() == code),
        _ => false,
    }
}

#[cfg(feature = "seaorm-postgres")]
async fn acquire_pg_control(
    db: &DatabaseConnection,
    deadline: Instant,
) -> Result<ControlConn, CancelError> {
    use sea_orm::sqlx::ConnectOptions;
    let pool = db.get_postgres_connection_pool();
    if let Some(conn) = pool.try_acquire() {
        return Ok(ControlConn::PgPooled(conn));
    }
    let rem = deadline.saturating_duration_since(Instant::now());
    if rem.is_zero() {
        return Err(CancelError::TimedOut);
    }
    let opts = pool.connect_options();
    match tokio::time::timeout(rem, (*opts).connect()).await {
        Ok(Ok(conn)) => Ok(ControlConn::PgDirect(conn)),
        Ok(Err(error)) => Err(CancelError::Failed {
            reason: format!("control connection failed: {error}"),
            conn: None,
        }),
        Err(_) => Err(CancelError::TimedOut),
    }
}

#[cfg(feature = "seaorm-postgres")]
async fn pg_cancel_backend(conn: &mut ControlConn, pid: i32) -> Result<(), SqlxError> {
    let query = sea_orm::sqlx::query("SELECT pg_cancel_backend($1)").bind(pid);
    match conn {
        ControlConn::PgPooled(c) => query.execute(&mut **c).await.map(|_| ()),
        ControlConn::PgDirect(c) => query.execute(c).await.map(|_| ()),
        #[cfg(feature = "seaorm-mysql")]
        _ => Ok(()),
    }
}
