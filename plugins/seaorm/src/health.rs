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

/// 业务池的 ping 要先取池内连接；取不到时用独立单连接池复查，池被业务占满不算数据库故障。
pub(crate) async fn probe(
    connection: &DatabaseConnection,
    fallback: &DatabaseConnection,
    duration: Duration,
) -> Result<(), ProbeError> {
    match timeout(duration, connection.ping()).await {
        Ok(Err(DbErr::ConnectionAcquire(ConnAcquireErr::Timeout))) | Err(_) => {}
        Ok(result) => return result.map_err(ProbeError::Failed),
    }
    timeout(duration, fallback.ping())
        .await
        .map_err(|_| ProbeError::TimedOut)?
        .map_err(ProbeError::Failed)
}
