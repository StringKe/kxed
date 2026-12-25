use super::control::{ControlConn, close_control};
use super::session::SessionHandle;
use sea_orm::DatabaseConnection;
use std::time::{Duration, Instant};

#[cfg(any(feature = "seaorm-mysql", feature = "seaorm-postgres"))]
use super::control::{TERMINATE_GRACE, acquire_control_for_session};

#[cfg(feature = "seaorm-mysql")]
use super::control::{MYSQL_SYNTAX_ERROR, exec_mysql_control, is_mysql_error};
#[cfg(any(feature = "seaorm-mysql", feature = "seaorm-postgres"))]
use sea_orm::SqlxError;

#[cfg(feature = "seaorm-mysql")]
const MYSQL_UNKNOWN_THREAD: u16 = 1094;
#[cfg(any(feature = "seaorm-mysql", feature = "seaorm-postgres"))]
const INITIAL_POLL_INTERVAL: Duration = Duration::from_millis(5);
#[cfg(any(feature = "seaorm-mysql", feature = "seaorm-postgres"))]
const MAX_POLL_INTERVAL: Duration = Duration::from_millis(20);

/// 发送会话终止指令并轮询服务端会话表确认目标会话已彻底退出后才返回 `true`。
#[cfg_attr(
    not(any(feature = "seaorm-mysql", feature = "seaorm-postgres")),
    allow(unused_variables)
)]
pub(super) async fn terminate_with_control(
    control: Option<ControlConn>,
    db: &DatabaseConnection,
    session: SessionHandle,
    cleanup_timeout: Duration,
    deadline: Option<Instant>,
) -> bool {
    if !session.supports_cancel() || cleanup_timeout.is_zero() {
        close_control(control).await;
        return false;
    }
    #[cfg(any(feature = "seaorm-mysql", feature = "seaorm-postgres"))]
    {
        let term_deadline = termination_deadline(cleanup_timeout, deadline);
        let mut conn = match control {
            Some(conn) => Some(conn),
            None => acquire_control_for_session(db, session, term_deadline)
                .await
                .ok(),
        };
        let terminated = if let Some(ref mut conn) = conn {
            match session {
                #[cfg(feature = "seaorm-mysql")]
                SessionHandle::MySql {
                    session_id,
                    is_tidb,
                } => terminate_and_confirm_mysql(conn, session_id, is_tidb, term_deadline).await,
                #[cfg(feature = "seaorm-postgres")]
                SessionHandle::Postgres { pid } => {
                    terminate_and_confirm_pg(conn, pid, term_deadline).await
                }
                SessionHandle::Unsupported => false,
            }
        } else {
            false
        };
        close_control(conn).await;
        terminated
    }
    #[cfg(not(any(feature = "seaorm-mysql", feature = "seaorm-postgres")))]
    {
        close_control(control).await;
        false
    }
}

#[cfg(any(feature = "seaorm-mysql", feature = "seaorm-postgres"))]
fn termination_deadline(cleanup_timeout: Duration, deadline: Option<Instant>) -> Instant {
    let now = Instant::now();
    match deadline {
        Some(existing) if existing > now => existing,
        Some(_) => now + cleanup_timeout.min(TERMINATE_GRACE),
        None => now + cleanup_timeout,
    }
}

#[cfg(feature = "seaorm-mysql")]
async fn terminate_and_confirm_mysql(
    conn: &mut ControlConn,
    session_id: u64,
    is_tidb: bool,
    deadline: Instant,
) -> bool {
    let rem = deadline.saturating_duration_since(Instant::now());
    if rem.is_zero() {
        return false;
    }
    match tokio::time::timeout(rem, mysql_kill_session(conn, session_id, is_tidb)).await {
        Ok(Ok(())) => {}
        Ok(Err(ref error)) if !is_tidb && is_mysql_error(error, MYSQL_UNKNOWN_THREAD) => {}
        Ok(Err(_)) | Err(_) => return false,
    }
    wait_mysql_session_gone(conn, session_id, is_tidb, deadline).await
}

#[cfg(feature = "seaorm-mysql")]
async fn mysql_kill_session(
    conn: &mut ControlConn,
    session_id: u64,
    is_tidb: bool,
) -> Result<(), SqlxError> {
    if is_tidb {
        let tidb_sql = format!("KILL TIDB {session_id}");
        match exec_mysql_control(conn, &tidb_sql).await {
            Ok(()) => return Ok(()),
            Err(ref error) if is_mysql_error(error, MYSQL_SYNTAX_ERROR) => {}
            Err(error) => return Err(error),
        }
    }
    exec_mysql_control(conn, &format!("KILL {session_id}")).await
}

#[cfg(feature = "seaorm-mysql")]
async fn wait_mysql_session_gone(
    conn: &mut ControlConn,
    session_id: u64,
    is_tidb: bool,
    deadline: Instant,
) -> bool {
    let mut use_cluster = is_tidb;
    let mut pause = INITIAL_POLL_INTERVAL;
    loop {
        let rem = deadline.saturating_duration_since(Instant::now());
        if rem.is_zero() {
            return false;
        }
        let table = if use_cluster {
            "INFORMATION_SCHEMA.CLUSTER_PROCESSLIST"
        } else {
            "INFORMATION_SCHEMA.PROCESSLIST"
        };
        let sql = format!("SELECT 1 FROM {table} WHERE ID = {session_id} LIMIT 1");
        match tokio::time::timeout(rem, mysql_has_row(conn, &sql)).await {
            Ok(Ok(false)) => return true,
            Ok(Ok(true)) => {}
            Ok(Err(SqlxError::Database(_))) if use_cluster => {
                use_cluster = false;
                continue;
            }
            Ok(Err(_)) | Err(_) => return false,
        }
        let rem = deadline.saturating_duration_since(Instant::now());
        if rem.is_zero() {
            return false;
        }
        tokio::time::sleep(pause.min(rem)).await;
        pause = (pause * 2).min(MAX_POLL_INTERVAL);
    }
}

#[cfg(feature = "seaorm-mysql")]
async fn mysql_has_row(conn: &mut ControlConn, sql: &str) -> Result<bool, SqlxError> {
    let query = sea_orm::sqlx::query(sea_orm::sqlx::AssertSqlSafe(sql.to_owned()));
    match conn {
        ControlConn::MysqlPooled(c) => query.fetch_optional(&mut **c).await.map(|r| r.is_some()),
        ControlConn::MysqlDirect(c) => query.fetch_optional(c).await.map(|r| r.is_some()),
        #[cfg(feature = "seaorm-postgres")]
        _ => Ok(false),
    }
}

#[cfg(feature = "seaorm-postgres")]
async fn terminate_and_confirm_pg(conn: &mut ControlConn, pid: i32, deadline: Instant) -> bool {
    let rem = deadline.saturating_duration_since(Instant::now());
    if rem.is_zero() {
        return false;
    }
    let terminate = pg_exec_pid(conn, "SELECT pg_terminate_backend($1)", pid);
    if !tokio::time::timeout(rem, terminate)
        .await
        .is_ok_and(|res| res.is_ok())
    {
        return false;
    }
    let mut pause = INITIAL_POLL_INTERVAL;
    loop {
        let rem = deadline.saturating_duration_since(Instant::now());
        if rem.is_zero() {
            return false;
        }
        match tokio::time::timeout(rem, pg_session_alive(conn, pid)).await {
            Ok(Ok(false)) => return true,
            Ok(Ok(true)) => {}
            Ok(Err(_)) | Err(_) => return false,
        }
        let rem = deadline.saturating_duration_since(Instant::now());
        if rem.is_zero() {
            return false;
        }
        tokio::time::sleep(pause.min(rem)).await;
        pause = (pause * 2).min(MAX_POLL_INTERVAL);
    }
}

#[cfg(feature = "seaorm-postgres")]
async fn pg_exec_pid(conn: &mut ControlConn, sql: &'static str, pid: i32) -> Result<(), SqlxError> {
    let query = sea_orm::sqlx::query(sql).bind(pid);
    match conn {
        ControlConn::PgPooled(c) => query.execute(&mut **c).await.map(|_| ()),
        ControlConn::PgDirect(c) => query.execute(c).await.map(|_| ()),
        #[cfg(feature = "seaorm-mysql")]
        _ => Ok(()),
    }
}

#[cfg(feature = "seaorm-postgres")]
async fn pg_session_alive(conn: &mut ControlConn, pid: i32) -> Result<bool, SqlxError> {
    let query =
        sea_orm::sqlx::query("SELECT 1 FROM pg_stat_activity WHERE pid = $1 LIMIT 1").bind(pid);
    match conn {
        ControlConn::PgPooled(c) => query.fetch_optional(&mut **c).await.map(|r| r.is_some()),
        ControlConn::PgDirect(c) => query.fetch_optional(c).await.map(|r| r.is_some()),
        #[cfg(feature = "seaorm-mysql")]
        _ => Ok(false),
    }
}
