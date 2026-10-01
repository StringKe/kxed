use crate::ErrorCause;
use kxed_core::plugin::PluginError;
use sea_orm::{ConnAcquireErr, ConnectionTrait, DatabaseConnection, DbBackend, DbErr, Statement};
use std::time::Duration;
use tokio::time::timeout;

pub(crate) const MYSQL_READ_ONLY: &str = "SELECT CAST(@@global.read_only AS SIGNED)";
const POSTGRES_READ_ONLY: &str = "SELECT pg_is_in_recovery()";

pub(crate) enum ProbeError {
    TimedOut,
    Failed(DbErr),
    /// 开启 `require_writable` 时连到的是只读节点。
    ReadOnly,
}

impl ProbeError {
    pub(crate) fn log(&self, message: &'static str) {
        match self {
            Self::TimedOut => tracing::warn!(kind = "timeout", "{message}"),
            Self::Failed(error) => crate::cause::warn(message, error),
            Self::ReadOnly => tracing::warn!(kind = "read_only", "{message}"),
        }
    }

    pub(crate) fn log_debug(&self, message: &'static str) {
        match self {
            Self::TimedOut => tracing::debug!(kind = "timeout", "{message}"),
            Self::Failed(error) => crate::cause::debug(message, error),
            Self::ReadOnly => tracing::debug!(kind = "read_only", "{message}"),
        }
    }
}

impl From<ProbeError> for PluginError {
    fn from(error: ProbeError) -> Self {
        crate::plugin::database_error(match error {
            ProbeError::TimedOut => "database health check timed out",
            ProbeError::Failed(_) => "database health check failed",
            ProbeError::ReadOnly => "database health check found a read-only server",
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PoolState {
    Served,
    /// 业务池在探测期限内没有给出能应答的连接，复查池应答正常。
    Exhausted,
}

/// 业务池的 ping 要先取池内连接；取不到时用独立单连接池复查，池被业务占满不算数据库故障，
/// 只计入 `kxed_database_pool_exhausted_total` 并告警，readiness 不因负载转红。
pub(crate) async fn probe(
    connection: &DatabaseConnection,
    fallback: &DatabaseConnection,
    duration: Duration,
    writable: bool,
) -> Result<PoolState, ProbeError> {
    match timeout(duration, check(connection, writable)).await {
        Ok(Err(ProbeError::Failed(DbErr::ConnectionAcquire(ConnAcquireErr::Timeout)))) | Err(_) => {
        }
        // WHY: 空闲期被服务端或中间设备断开的池内连接只说明这一条连接已死，由复查池判断数据库本身
        Ok(Err(ProbeError::Failed(error))) if stale(&error) => {
            timeout(duration, check(fallback, writable))
                .await
                .map_err(|_| ProbeError::TimedOut)??;
            crate::cause::debug(
                "database pool connection failed; the probe pool answered",
                &error,
            );
            return Ok(PoolState::Served);
        }
        Ok(result) => return result.map(|()| PoolState::Served),
    }
    timeout(duration, check(fallback, writable))
        .await
        .map_err(|_| ProbeError::TimedOut)??;
    metrics::counter!("kxed_database_pool_exhausted_total").increment(1);
    tracing::warn!(
        kind = "pool_exhausted",
        "database business pool gave no responsive connection; the probe pool answered"
    );
    Ok(PoolState::Exhausted)
}

/// 池已关闭或占满不是单条连接的问题，复查池仍会应答，不能拿它掩盖。
fn stale(error: &DbErr) -> bool {
    let cause = ErrorCause::of(error);
    cause.connection && !matches!(cause.kind, "pool_timeout" | "pool_closed")
}

async fn check(connection: &DatabaseConnection, writable: bool) -> Result<(), ProbeError> {
    if !writable {
        return connection.ping().await.map_err(ProbeError::Failed);
    }
    match read_only(connection).await {
        Ok(false) => Ok(()),
        Ok(true) => Err(ProbeError::ReadOnly),
        Err(error) => Err(ProbeError::Failed(error)),
    }
}

/// 主库被降为只读或成了恢复中的备库时连接照常应答，只有查询服务端状态才能发现。
async fn read_only(connection: &DatabaseConnection) -> Result<bool, DbErr> {
    let backend = connection.get_database_backend();
    let sql = match backend {
        DbBackend::Postgres => POSTGRES_READ_ONLY,
        DbBackend::MySql => MYSQL_READ_ONLY,
        _ => return connection.ping().await.map(|()| false),
    };
    let row = connection
        .query_one_raw(Statement::from_string(backend, sql))
        .await?
        .ok_or_else(|| DbErr::RecordNotFound("read-only state".to_owned()))?;
    if backend == DbBackend::Postgres {
        row.try_get_by_index::<bool>(0)
    } else {
        row.try_get_by_index::<i64>(0).map(|value| value != 0)
    }
}
