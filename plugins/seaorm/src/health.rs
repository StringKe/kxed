use kxed_core::plugin::PluginError;
use sea_orm::{ConnAcquireErr, DatabaseConnection, DbErr};
use std::time::Duration;
use tokio::time::timeout;

pub(crate) enum ProbeError {
    TimedOut,
    Failed(DbErr),
}

impl ProbeError {
    pub(crate) fn log(&self, message: &'static str) {
        match self {
            Self::TimedOut => tracing::warn!(kind = "timeout", "{message}"),
            Self::Failed(error) => crate::cause::warn(message, error),
        }
    }

    pub(crate) fn log_debug(&self, message: &'static str) {
        match self {
            Self::TimedOut => tracing::debug!(kind = "timeout", "{message}"),
            Self::Failed(error) => crate::cause::debug(message, error),
        }
    }
}

impl From<ProbeError> for PluginError {
    fn from(error: ProbeError) -> Self {
        crate::plugin::database_error(match error {
            ProbeError::TimedOut => "database health check timed out",
            ProbeError::Failed(_) => "database health check failed",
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
) -> Result<PoolState, ProbeError> {
    match timeout(duration, connection.ping()).await {
        Ok(Err(DbErr::ConnectionAcquire(ConnAcquireErr::Timeout))) | Err(_) => {}
        Ok(result) => {
            return result
                .map(|()| PoolState::Served)
                .map_err(ProbeError::Failed)
        }
    }
    timeout(duration, fallback.ping())
        .await
        .map_err(|_| ProbeError::TimedOut)?
        .map_err(ProbeError::Failed)?;
    metrics::counter!("kxed_database_pool_exhausted_total").increment(1);
    tracing::warn!(
        kind = "pool_exhausted",
        "database business pool gave no responsive connection; the probe pool answered"
    );
    Ok(PoolState::Exhausted)
}

/// sqlx 在 `after_release` 之后仍做一次无期限且无法关闭的归还 ping；这次限时 ping 先筛掉已不应答的连接，
/// 超时返回错误让 sqlx 直接硬关闭，跳过它的 ping 与需要对端应答的正常关闭。
#[cfg(any(feature = "postgres", feature = "mysql", feature = "sqlite"))]
pub(crate) async fn release_ping<C: sea_orm::sqlx::Connection>(
    connection: &mut C,
    limit: Duration,
) -> Result<bool, sea_orm::SqlxError> {
    bounded_ping(limit, connection.ping()).await
}

/// 被硬关闭的连接在服务端可能仍在执行被取消的语句，计数让运维看见池外连接的来源。
#[cfg(any(feature = "postgres", feature = "mysql", feature = "sqlite"))]
pub(crate) async fn bounded_ping(
    limit: Duration,
    ping: impl std::future::Future<Output = Result<(), sea_orm::SqlxError>>,
) -> Result<bool, sea_orm::SqlxError> {
    let result = match timeout(limit, ping).await {
        Ok(result) => result.map(|()| true),
        Err(_) => {
            release_closed("timeout");
            return Err(sea_orm::SqlxError::Io(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                "connection release ping timed out",
            )));
        }
    };
    if result.is_err() {
        release_closed("error");
    }
    result
}

#[cfg(any(feature = "postgres", feature = "mysql", feature = "sqlite"))]
fn release_closed(reason: &'static str) {
    metrics::counter!("kxed_database_release_closed_total", "reason" => reason).increment(1);
}
