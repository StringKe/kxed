use crate::ResourceError;
use sea_orm::DbErr;
use std::fmt;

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

/// 写事务 COMMIT 的非 SQL 错误（连接断开、回执丢失）不能证明事务没有生效。
pub(super) fn commit_failure(error: DbErr) -> StoreError {
    if error.sql_err().is_some() {
        return StoreError::Database(error);
    }
    tracing::error!(error = ?error, "Fly database commit outcome unknown");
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
