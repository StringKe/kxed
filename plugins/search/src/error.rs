use crate::log_gate::LogGate;
use kxed_plugin_seaorm::sea_orm::DbErr;
use kxed_plugin_seaorm::ErrorCause;
use std::fmt;

/// 搜索调用的稳定错误类别。消息只由本 crate 构造，不携带连接串、SQL 或引擎原始回包。
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum SearchError {
    /// 引擎或回表数据库暂时不可达；调用方可重试，不影响进程 readiness。
    Unavailable,
    InvalidRequest(String),
    Unsupported(String),
    Engine(String),
}

impl SearchError {
    pub(crate) fn invalid(message: impl Into<String>) -> Self {
        Self::InvalidRequest(message.into())
    }

    pub(crate) fn unsupported(message: impl Into<String>) -> Self {
        Self::Unsupported(message.into())
    }

    /// `DbErr` 的 Display 可能带连接串或 SQL，日志与返回值都只保留类别。连接层故障与语句超时、锁等待、
    /// BUSY 这类暂时性错误都归为 `Unavailable`，relay 不因数据库抖动或慢盘消耗重试次数。
    pub(crate) fn database(operation: &'static str, error: &DbErr) -> Self {
        static GATE: LogGate = LogGate::new();
        let cause = ErrorCause::of(error);
        if let Some(suppressed) = GATE.admit() {
            tracing::warn!(
                kind = cause.kind,
                code = cause.code.as_deref(),
                detail = cause.detail.as_deref(),
                connection = cause.connection,
                transient = cause.transient,
                operation,
                suppressed,
                "search database call failed"
            );
        }
        if cause.connection || cause.transient {
            Self::Unavailable
        } else {
            Self::Engine(format!("{operation} failed"))
        }
    }
}

impl fmt::Display for SearchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unavailable => f.write_str("search engine is unavailable"),
            Self::InvalidRequest(message) => write!(f, "invalid search request: {message}"),
            Self::Unsupported(message) => write!(f, "unsupported by the search engine: {message}"),
            Self::Engine(message) => write!(f, "search engine error: {message}"),
        }
    }
}

impl std::error::Error for SearchError {}

#[cfg(test)]
mod tests {
    use super::SearchError;
    use kxed_plugin_seaorm::sea_orm::{sqlx, ConnAcquireErr, DbErr, RuntimeErr};
    use std::sync::Arc;

    fn sqlx_query(error: sqlx::Error) -> DbErr {
        DbErr::Query(RuntimeErr::SqlxError(Arc::new(error)))
    }

    #[test]
    fn connection_failures_during_a_query_are_unavailable() {
        let reset = std::io::Error::from(std::io::ErrorKind::ConnectionReset);
        let exec = DbErr::Exec(RuntimeErr::SqlxError(Arc::new(sqlx::Error::PoolClosed)));
        for error in [
            sqlx_query(sqlx::Error::Io(reset)),
            sqlx_query(sqlx::Error::Protocol("unexpected message".to_owned())),
            sqlx_query(sqlx::Error::PoolTimedOut),
            sqlx_query(sqlx::Error::WorkerCrashed),
            exec,
            DbErr::ConnectionAcquire(ConnAcquireErr::Timeout),
        ] {
            let classified = SearchError::database("test", &error);
            assert_eq!(classified, SearchError::Unavailable, "{error:?}");
        }
    }

    /// 服务端在执行中返回的错误包，只带 SQLSTATE。
    #[derive(Debug)]
    struct Coded(&'static str);

    impl std::fmt::Display for Coded {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            write!(f, "server error {}", self.0)
        }
    }

    impl std::error::Error for Coded {}

    impl sqlx::error::DatabaseError for Coded {
        fn message(&self) -> &str {
            "server error"
        }

        fn code(&self) -> Option<std::borrow::Cow<'_, str>> {
            Some(std::borrow::Cow::Borrowed(self.0))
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

        fn kind(&self) -> sqlx::error::ErrorKind {
            sqlx::error::ErrorKind::Other
        }
    }

    /// 服务端关停或连接异常的错误码不消耗 relay 的 attempts；语句本身的错误码仍是引擎错误。
    #[test]
    fn connection_class_database_errors_are_unavailable() {
        let coded = |code: &'static str| sqlx_query(sqlx::Error::Database(Box::new(Coded(code))));
        for code in ["57P01", "08006", "08S01", "25006"] {
            let classified = SearchError::database("test", &coded(code));
            assert_eq!(classified, SearchError::Unavailable, "{code}");
        }
        let unique = SearchError::database("test", &coded("23505"));
        assert_eq!(unique, SearchError::Engine("test failed".to_owned()));
    }

    /// 语句超时、锁等待、死锁与序列化冲突同样按不可用退避，不让慢库把正常变更推进 dead letter。
    #[test]
    fn transient_database_errors_are_unavailable() {
        let coded = |code: &'static str| sqlx_query(sqlx::Error::Database(Box::new(Coded(code))));
        for code in [
            "57014", "55P03", "40001", "40P01", "53100", "53200", "53400",
        ] {
            let classified = SearchError::database("test", &coded(code));
            assert_eq!(classified, SearchError::Unavailable, "{code}");
        }
    }

    #[test]
    fn statement_failures_stay_engine_errors() {
        for error in [
            sqlx_query(sqlx::Error::RowNotFound),
            sqlx_query(sqlx::Error::ColumnNotFound("title".to_owned())),
            DbErr::Query(RuntimeErr::Internal("bad statement".to_owned())),
            DbErr::RecordNotFound("item".to_owned()),
        ] {
            let classified = SearchError::database("test", &error);
            assert_eq!(
                classified,
                SearchError::Engine("test failed".to_owned()),
                "{error:?}"
            );
        }
    }
}
