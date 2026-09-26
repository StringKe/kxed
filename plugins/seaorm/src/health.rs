use kxed_core::plugin::PluginError;
use sea_orm::{ConnAcquireErr, DatabaseConnection, DbErr};
use std::time::Duration;
use tokio::time::timeout;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HealthVerdict {
    Ready,
    NotReady,
}

// WHY: 依赖探测抖动只该让 readiness 转红，所以降级要求连续失败达到阈值、恢复只要一次成功，
// 并且走 not_ready_soft 不触碰 admission，避免一次抖动把本机踢出 Resident 放置候选集。
pub(crate) struct HealthGate {
    threshold: u32,
    consecutive_failures: u32,
    degraded: bool,
}

impl HealthGate {
    pub(crate) fn new(threshold: u32) -> Self {
        Self {
            threshold: threshold.max(1),
            consecutive_failures: 0,
            degraded: false,
        }
    }

    pub(crate) fn degraded(&self) -> bool {
        self.degraded
    }

    pub(crate) fn record(&mut self, healthy: bool) -> Option<HealthVerdict> {
        if healthy {
            self.consecutive_failures = 0;
            if !self.degraded {
                return None;
            }
            self.degraded = false;
            return Some(HealthVerdict::Ready);
        }
        self.consecutive_failures = self.consecutive_failures.saturating_add(1);
        if self.degraded || self.consecutive_failures < self.threshold {
            return None;
        }
        self.degraded = true;
        Some(HealthVerdict::NotReady)
    }
}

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
