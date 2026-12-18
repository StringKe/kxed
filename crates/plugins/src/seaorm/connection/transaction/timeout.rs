use kxed_core::{call_failure_error_of, AppErr, CallFailure, FailureClass, StatusCode};
use sea_orm::IsolationLevel;
use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Duration;
use tokio::sync::oneshot;

/// 事务超时或失败后，取消在途语句并等待回滚确认的默认清理期限。
pub const DEFAULT_TRANSACTION_CLEANUP_TIMEOUT: Duration = Duration::from_secs(2);

/// 单次带超时事务的预算与清理配置；不修改连接池全局超时默认值。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TransactionTimeoutOptions {
    budget: Duration,
    cleanup: Duration,
    isolation_level: Option<IsolationLevel>,
    lock_wait_timeout: Option<Duration>,
}

impl TransactionTimeoutOptions {
    pub fn new(budget: Duration) -> Self {
        Self {
            budget,
            cleanup: DEFAULT_TRANSACTION_CLEANUP_TIMEOUT,
            isolation_level: None,
            lock_wait_timeout: None,
        }
    }

    /// 覆盖超时后的取消语句与回滚确认期限；默认 [`DEFAULT_TRANSACTION_CLEANUP_TIMEOUT`]。
    pub fn with_cleanup(mut self, cleanup: Duration) -> Self {
        self.cleanup = cleanup;
        self
    }

    /// 指定本次事务的隔离级别；默认 `None`（不发 `SET TRANSACTION`，兼容 TiDB Cloud Essential）。
    pub fn with_isolation_level(mut self, isolation_level: IsolationLevel) -> Self {
        self.isolation_level = Some(isolation_level);
        self
    }

    /// 设置本次事务局部的锁等待上限（MySQL/TiDB 向上取整为 `1..=3600` 秒的会话级 `innodb_lock_wait_timeout`，
    /// 事务结束前自动恢复原值；PostgreSQL 为 `SET LOCAL lock_timeout`）；默认 `None` 不发送。
    pub fn with_lock_wait_timeout(mut self, timeout: Duration) -> Self {
        self.lock_wait_timeout = Some(timeout);
        self
    }

    pub const fn budget(&self) -> Duration {
        self.budget
    }

    pub const fn cleanup(&self) -> Duration {
        self.cleanup
    }

    pub const fn isolation_level(&self) -> Option<IsolationLevel> {
        self.isolation_level
    }

    pub const fn lock_wait_timeout(&self) -> Option<Duration> {
        self.lock_wait_timeout
    }
}

impl From<Duration> for TransactionTimeoutOptions {
    fn from(budget: Duration) -> Self {
        Self::new(budget)
    }
}

/// 事务超过预算时所处的阶段；仅 `Commit` 阶段超时存在已提交的不确定性。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TimeoutPhase {
    Begin,
    Body,
    Commit,
}

/// 事务超时取消或失败后的回滚确认结论。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RollbackConfirmation {
    /// 服务端已确认回滚完成，且可证明本事务不再持有也不会再获得任何锁，连接干净归还连接池。
    Confirmed,
    /// 清理期限内未收到回滚确认；连接已从池中隔离丢弃，不再回池。
    TimedOut { session_terminated: bool },
    /// 无法证明服务端无残余锁（如 TiDB 取消在途语句后）、取消/校验/回滚失败或句柄泄漏；连接已从池中隔离丢弃，不再回池，`session_terminated` 为 `true` 表示已确认服务端会话退出。
    Isolated {
        reason: String,
        session_terminated: bool,
    },
}

impl RollbackConfirmation {
    pub fn is_confirmed(&self) -> bool {
        matches!(self, Self::Confirmed)
    }

    pub fn is_timed_out(&self) -> bool {
        matches!(self, Self::TimedOut { .. })
    }

    pub fn is_isolated(&self) -> bool {
        matches!(self, Self::Isolated { .. })
    }

    /// 连接是否已被隔离丢弃（`TimedOut` 与 `Isolated` 均不再放回连接池）。
    pub fn is_connection_discarded(&self) -> bool {
        !self.is_confirmed()
    }
}

/// 可 `.await` 的回滚确认句柄；即使丢弃句柄，后台取消、回滚或隔离任务仍会继续完成。
pub struct RollbackHandle {
    receiver: oneshot::Receiver<RollbackConfirmation>,
}

impl RollbackHandle {
    pub(super) fn ready(confirmation: RollbackConfirmation) -> Self {
        let (tx, rx) = oneshot::channel();
        let _ = tx.send(confirmation);
        Self { receiver: rx }
    }

    pub(super) fn spawn<F>(task: F) -> Self
    where
        F: Future<Output = RollbackConfirmation> + Send + 'static,
    {
        let (tx, rx) = oneshot::channel();
        tokio::spawn(async move {
            let confirmation = task.await;
            let _ = tx.send(confirmation);
        });
        Self { receiver: rx }
    }
}

impl fmt::Debug for RollbackHandle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RollbackHandle").finish_non_exhaustive()
    }
}

impl Future for RollbackHandle {
    type Output = RollbackConfirmation;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        match Pin::new(&mut self.receiver).poll(cx) {
            Poll::Ready(Ok(confirmation)) => Poll::Ready(confirmation),
            Poll::Ready(Err(_)) => Poll::Ready(RollbackConfirmation::Isolated {
                reason: "rollback confirmation task aborted".to_owned(),
                session_terminated: false,
            }),
            Poll::Pending => Poll::Pending,
        }
    }
}

/// 带超时事务的执行错误；`TimedOut` 立即返回以守住调用方预算，并通过 `rollback` 提供可 `.await` 的回滚确认。
#[derive(Debug)]
#[non_exhaustive]
pub enum TimedTransactionError {
    Failed {
        error: AppErr,
        rollback: Option<RollbackHandle>,
    },
    TimedOut {
        phase: TimeoutPhase,
        rollback: RollbackHandle,
    },
}

impl TimedTransactionError {
    /// 等待关联的后台回滚或隔离任务完成；若事务尚未建立（如 `BEGIN` 失败）则返回 `None`。
    pub async fn wait_rollback(self) -> Option<RollbackConfirmation> {
        match self {
            Self::TimedOut { rollback, .. } => Some(rollback.await),
            Self::Failed { rollback, .. } => match rollback {
                Some(handle) => Some(handle.await),
                None => None,
            },
        }
    }

    pub fn is_timed_out(&self) -> bool {
        matches!(self, Self::TimedOut { .. })
    }

    /// 拆出用于向上层返回的 `AppErr` 以及可 `.await` 的回滚确认句柄。
    pub fn split(self) -> (AppErr, Option<RollbackHandle>) {
        match self {
            Self::Failed { error, rollback } => (error, rollback),
            Self::TimedOut { phase, rollback } => (
                call_failure_error_of(&TimeoutFailure(phase), StatusCode::GATEWAY_TIMEOUT),
                Some(rollback),
            ),
        }
    }
}

impl fmt::Display for TimedTransactionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Failed { error, .. } => fmt::Display::fmt(error, f),
            Self::TimedOut {
                phase: TimeoutPhase::Begin,
                ..
            } => f.write_str("database transaction begin timed out"),
            Self::TimedOut {
                phase: TimeoutPhase::Body,
                ..
            } => f.write_str("database transaction timed out"),
            Self::TimedOut {
                phase: TimeoutPhase::Commit,
                ..
            } => f.write_str("database transaction commit timed out; outcome is indeterminate"),
        }
    }
}

impl std::error::Error for TimedTransactionError {}

#[derive(Debug)]
struct TimeoutFailure(TimeoutPhase);

impl std::error::Error for TimeoutFailure {}

impl fmt::Display for TimeoutFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            TimeoutPhase::Begin => f.write_str("database transaction begin timed out"),
            TimeoutPhase::Body => f.write_str("database transaction timed out"),
            TimeoutPhase::Commit => {
                f.write_str("database transaction commit timed out; outcome is indeterminate")
            }
        }
    }
}

impl CallFailure for TimeoutFailure {
    fn code(&self) -> &'static str {
        "database_transaction_timeout"
    }

    fn class(&self) -> FailureClass {
        match self.0 {
            TimeoutPhase::Begin | TimeoutPhase::Body => FailureClass::NotExecuted,
            TimeoutPhase::Commit => FailureClass::Indeterminate,
        }
    }

    fn may_have_executed(&self) -> bool {
        matches!(self.0, TimeoutPhase::Commit)
    }
}

impl From<TimedTransactionError> for AppErr {
    fn from(error: TimedTransactionError) -> Self {
        match error {
            TimedTransactionError::Failed { error, .. } => error,
            TimedTransactionError::TimedOut { phase, .. } => {
                call_failure_error_of(&TimeoutFailure(phase), StatusCode::GATEWAY_TIMEOUT)
            }
        }
    }
}
