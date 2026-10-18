//! 写事务 COMMIT 的结局：明确回滚按冲突重试，结局不明按未确认核对。

use super::super::error::{commit_failure, rolled_back, settle, COMMIT_TIMEOUT};
use crate::{ResourceError, ResourceErrorKind};

#[test]
fn rollback_codes_are_recognised_by_sqlstate_or_error_number() {
    assert!(rolled_back(Some("40001"), None));
    assert!(rolled_back(Some("40P01"), None));
    assert!(rolled_back(Some("HY000"), Some(1213)));
    assert!(rolled_back(Some("HY000"), Some(9007)));
    assert!(rolled_back(None, Some(8022)));
    assert!(!rolled_back(Some("23505"), None));
    assert!(!rolled_back(Some("HY000"), Some(1205)));
    assert!(!rolled_back(None, None));
}

#[test]
fn a_lost_commit_reply_is_unconfirmed_rather_than_retryable() {
    let lost = sea_orm::DbErr::Conn(sea_orm::RuntimeErr::Internal("connection reset".into()));
    let error = ResourceError::from(commit_failure(lost));
    assert_eq!(error.kind(), ResourceErrorKind::Unconfirmed);
    assert!(!error.is_retryable());
    assert!(!error.message().contains("connection reset"), "{error}");
}

#[test]
fn database_errors_convert_with_question_mark_by_whether_they_ran() {
    use crate::seaorm::StoreError;
    use sea_orm::{ConnAcquireErr, DbErr};
    fn find() -> Result<(), ResourceError> {
        let acquired: Result<(), DbErr> = Err(DbErr::ConnectionAcquire(ConnAcquireErr::Timeout));
        acquired?;
        Ok(())
    }
    assert_eq!(find().unwrap_err().kind(), ResourceErrorKind::Failed);
    let missing = ResourceError::from(DbErr::RecordNotFound("note".into()));
    assert_eq!(missing.kind(), ResourceErrorKind::NotFound);
    let custom = ResourceError::from(DbErr::Custom("broken".into()));
    assert_eq!(custom.kind(), ResourceErrorKind::Unconfirmed);
    assert!(!custom.message().contains("broken"), "{custom}");
    let wrapped = ResourceError::from(StoreError::Database(DbErr::Custom("broken".into())));
    assert_eq!(wrapped, custom);
}

#[tokio::test(start_paused = true)]
async fn a_commit_stalled_past_its_deadline_is_unconfirmed() {
    let started = tokio::time::Instant::now();
    let stalled = std::future::pending::<Result<(), sea_orm::DbErr>>();
    let outcome = settle(stalled, COMMIT_TIMEOUT).await;
    let error = ResourceError::from(outcome.unwrap_err());
    assert_eq!(error.kind(), ResourceErrorKind::Unconfirmed);
    assert!(!error.is_retryable());
    assert!(started.elapsed() >= COMMIT_TIMEOUT);
}

#[cfg(any(
    feature = "storage-postgres",
    feature = "storage-mysql",
    feature = "storage-sqlite"
))]
mod database {
    use super::*;
    use sea_orm::sqlx::error::{DatabaseError, ErrorKind};
    use sea_orm::{DbErr, RuntimeErr, SqlxError};
    use std::borrow::Cow;
    use std::sync::Arc;

    /// 只带 SQLSTATE 的数据库错误，与驱动在 COMMIT 上回报的形状相同。
    #[derive(Debug)]
    struct Sqlstate(&'static str);

    impl std::fmt::Display for Sqlstate {
        fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            write!(formatter, "sqlstate {}", self.0)
        }
    }

    impl std::error::Error for Sqlstate {}

    impl DatabaseError for Sqlstate {
        fn message(&self) -> &str {
            self.0
        }

        fn code(&self) -> Option<Cow<'_, str>> {
            Some(Cow::Borrowed(self.0))
        }

        fn as_error(&self) -> &(dyn std::error::Error + Send + Sync + 'static) {
            self
        }

        fn as_error_mut(&mut self) -> &mut (dyn std::error::Error + Send + Sync + 'static) {
            self
        }

        fn into_error(self: Box<Self>) -> Box<dyn std::error::Error + Send + Sync + 'static> {
            self
        }

        fn kind(&self) -> ErrorKind {
            ErrorKind::Other
        }
    }

    fn commit_error(code: &'static str) -> DbErr {
        let error = SqlxError::Database(Box::new(Sqlstate(code)));
        DbErr::Exec(RuntimeErr::SqlxError(Arc::new(error)))
    }

    #[test]
    fn a_deadlock_at_commit_is_a_conflict_the_user_can_retry() {
        let error = ResourceError::from(commit_failure(commit_error("40P01")));
        assert_eq!(error.kind(), ResourceErrorKind::Conflict);
        assert_eq!(
            error.message(),
            "The save conflicted with another change; reload, make your changes again and save"
        );
    }

    #[test]
    fn other_database_errors_at_commit_keep_their_existing_outcome() {
        let error = ResourceError::from(commit_failure(commit_error("08006")));
        assert_eq!(error.kind(), ResourceErrorKind::Unconfirmed);
    }
}
