use crate::ResourceError;
use sea_orm::{DatabaseTransaction, DbErr};
use std::{fmt, future::Future, time::Duration};

#[derive(Debug)]
pub enum StoreError {
    Resource(ResourceError),
    Database(DbErr),
}

pub type StoreResult<T> = Result<T, StoreError>;

impl From<ResourceError> for StoreError {
    fn from(error: ResourceError) -> Self {
        Self::Resource(error)
    }
}

impl From<DbErr> for StoreError {
    fn from(error: DbErr) -> Self {
        Self::Database(error)
    }
}

impl fmt::Display for StoreError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Resource(error) => error.fmt(formatter),
            Self::Database(_) => formatter.write_str("Database operation failed"),
        }
    }
}

impl std::error::Error for StoreError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Resource(error) => Some(error),
            Self::Database(error) => Some(error),
        }
    }
}

/// 短于 Livecell 默认 `command_timeout`（20 s），否则命令期限先到，Unconfirmed 到不了页面。
pub(super) const COMMIT_TIMEOUT: Duration = Duration::from_secs(5);

/// 写事务的 COMMIT。它在独立任务里执行到底，超过期限只放弃等待，结果按未确认处理。
pub(super) async fn commit(transaction: DatabaseTransaction) -> StoreResult<()> {
    settle(transaction.commit(), COMMIT_TIMEOUT).await
}

pub(super) async fn settle<F>(commit: F, limit: Duration) -> StoreResult<()>
where
    F: Future<Output = Result<(), DbErr>> + Send + 'static,
{
    match tokio::time::timeout(limit, tokio::spawn(commit)).await {
        Ok(Ok(committed)) => committed.map_err(commit_failure),
        Ok(Err(error)) if error.is_panic() => std::panic::resume_unwind(error.into_panic()),
        Ok(Err(error)) => Err(commit_failure(DbErr::Custom(error.to_string()))),
        Err(_) => {
            tracing::error!(limit = ?limit, "Fly database commit outlived its deadline; outcome unknown");
            Err(unconfirmed())
        }
    }
}

/// 写事务 COMMIT 的非 SQL 错误（连接断开、回执丢失）不能证明事务没有生效。
pub(super) fn commit_failure(error: DbErr) -> StoreError {
    if error.sql_err().is_some() {
        return StoreError::Database(error);
    }
    tracing::error!(error = ?error, "Fly database commit outcome unknown");
    unconfirmed()
}

fn unconfirmed() -> StoreError {
    ResourceError::unconfirmed(
        "The save could not be confirmed. Check the list before trying again.",
    )
    .into()
}

impl From<StoreError> for ResourceError {
    fn from(error: StoreError) -> Self {
        match error {
            StoreError::Resource(error) => error,
            StoreError::Database(error) => {
                if error.sql_err().is_some() {
                    return Self::conflict("The operation conflicts with existing data");
                }
                if matches!(error, DbErr::RecordNotFound(_) | DbErr::RecordNotUpdated) {
                    return Self::not_found("Record not found");
                }
                tracing::error!(error = ?error, "Fly database operation failed");
                Self::failed("Database operation failed")
            }
        }
    }
}
